//! Starting and stopping the proxy inside the app, and passing its events to the store.
//! The proxy runs on a small tokio runtime of its own; closing the window stops it (the
//! Node proxy kept running detached: the two now live in one process, ADR-001).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use pro_xy::Proxy;
use pro_xy::config::{self, Config};
use pro_xy::events::{Event, Sink};
use tokio::runtime::Runtime;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::task::JoinHandle;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Stopped,
    /// `open`: other machines can use it (`listenAll`), not only this one.
    Running {
        port: u16,
        open: bool,
    },
    Failed(String),
}

pub enum StartError {
    /// No ~/.pro-xyrc.json: the window offers to create the default one.
    NoConfig(PathBuf),
    Other(String),
}

pub struct Control {
    runtime: Runtime,
    home: PathBuf,
    sink: Sink,
    events: UnboundedReceiver<Event>,
    /// Passes events on to `pro-xy-native tail` through the control socket (ADR-022).
    hub: pro_xy::control_socket::Hub,
    socket_task: Option<JoinHandle<()>>,
    proxy: Option<Proxy>,
    task: Option<JoinHandle<std::io::Result<()>>>,
    pub status: Status,
    reloads_seen: u64,
}

impl Control {
    pub fn new(home: &Path, wake: Arc<dyn Fn() + Send + Sync>) -> std::io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("proxy")
            .enable_all()
            .build()?;
        let (sink, events) = Sink::new(wake);
        Ok(Self {
            runtime,
            home: home.to_owned(),
            sink,
            events,
            hub: Default::default(),
            socket_task: None,
            proxy: None,
            task: None,
            status: Status::Stopped,
            reloads_seen: 0,
        })
    }

    pub fn proxy(&self) -> Option<&Proxy> {
        self.proxy
            .as_ref()
            .filter(|_| matches!(self.status, Status::Running { .. }))
    }

    pub fn runtime(&self) -> &Runtime {
        &self.runtime
    }

    /// Follows a config reloaded from the file (ADR-019): the status shows its port and
    /// `listenAll`. Returns true when the proxy reloaded the file since the last call.
    pub fn sync_reloads(&mut self) -> bool {
        let Some(proxy) = self.proxy() else {
            return false;
        };
        let (reloads, config) = (proxy.reloads(), proxy.config());
        if reloads == self.reloads_seen {
            return false;
        }
        self.reloads_seen = reloads;
        self.status = Status::Running {
            port: config.port(),
            open: config.listen_all(),
        };
        true
    }

    /// Why the config file's contents are not in use, while the proxy runs.
    pub fn file_problem(&self) -> Option<String> {
        self.proxy().and_then(Proxy::file_problem)
    }

    /// The config in use, or the file's when the proxy isn't running.
    pub fn config(&self) -> Result<Option<Config>, String> {
        match self.proxy() {
            Some(p) => Ok(Some((*p.config()).clone())),
            None => config::load(&self.home, false).map_err(|e| e.to_string()),
        }
    }

    pub fn start(&mut self) -> Result<(), StartError> {
        if matches!(self.status, Status::Running { .. }) {
            return Ok(());
        }
        let config = match config::load(&self.home, false) {
            Ok(Some(c)) => c,
            Ok(None) => return Err(StartError::NoConfig(config::config_path(&self.home))),
            Err(e) => return Err(StartError::Other(e.to_string())),
        };
        let (port, open) = (config.port(), config.listen_all());
        let proxy = Proxy::new(&self.home, config, false, Some(self.sink.clone()));
        proxy.log_start();
        let runner = proxy.clone();
        self.task = Some(self.runtime.spawn(async move { runner.run().await }));
        self.socket_task = Some(
            self.runtime
                .spawn(serve_socket(proxy.clone(), self.hub.clone())),
        );
        self.proxy = Some(proxy);
        self.reloads_seen = 0;
        self.status = Status::Running { port, open };
        Ok(())
    }

    pub fn stop(&mut self) {
        if let Some(task) = self.socket_task.take() {
            task.abort();
        }
        if let Some(task) = self.task.take() {
            task.abort();
        }
        if let Some(proxy) = self.proxy.take() {
            proxy
                .log()
                .log(pro_xy::log::Level::Info, "pro-xy", "Proxy server stopped.");
        }
        self.status = Status::Stopped;
    }

    pub fn restart(&mut self) -> Result<(), StartError> {
        self.stop();
        self.start()
    }

    /// Writes the default config (the window asked first). Refuses to overwrite.
    pub fn create_default_config(&self) -> Result<(), String> {
        let path = config::config_path(&self.home);
        if path.exists() {
            return Err(format!("{} already exists", path.display()));
        }
        let config = Config::from_value(config::default_config()).map_err(|e| e.to_owned())?;
        config::save(&self.home, &config).map_err(|e| e.to_string())
    }

    /// pro-xy's setConfig when running; otherwise just the file.
    pub fn set_config(&mut self, value: serde_json::Value) -> Result<(), String> {
        let listen = Config::from_value(value.clone())
            .map(|c| (c.port(), c.listen_all()))
            .ok();
        match &self.proxy {
            Some(p) => {
                p.set_config(value).map_err(|e| e.to_string())?;
                if let (Some((port, open)), Status::Running { .. }) = (listen, &self.status) {
                    self.status = Status::Running { port, open };
                }
                Ok(())
            }
            None => {
                let config = Config::from_value(value).map_err(|e| e.to_owned())?;
                config::save(&self.home, &config).map_err(|e| e.to_string())
            }
        }
    }

    /// New events since the last call, and notices a proxy that stopped on its own.
    pub fn poll(&mut self, mut each: impl FnMut(Event)) {
        while let Ok(event) = self.events.try_recv() {
            self.hub.publish(&event);
            each(event);
        }
        if self.task.as_ref().is_some_and(JoinHandle::is_finished) {
            let task = self.task.take().expect("INFALLIBLE: checked just above");
            let result = self.runtime.block_on(task);
            self.proxy = None;
            self.status = match result {
                Ok(Ok(())) => Status::Stopped,
                Ok(Err(e)) => Status::Failed(e.to_string()),
                Err(e) if e.is_cancelled() => Status::Stopped,
                Err(e) => Status::Failed(e.to_string()),
            };
        }
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Serves the control socket for `proxy`; when it can't (another proxy serves it), says so in
/// the log and carries on without it.
pub async fn serve_socket(proxy: Proxy, hub: pro_xy::control_socket::Hub) {
    #[cfg(unix)]
    if let Err(e) = pro_xy::control_socket::serve(proxy.clone(), hub).await {
        proxy.log().log(
            pro_xy::log::Level::Warn,
            "pro-xy",
            &format!("No control socket (pro-xy-native tail won't see this proxy): {e}"),
        );
    }
    #[cfg(not(unix))]
    let _ = (proxy, hub);
}
