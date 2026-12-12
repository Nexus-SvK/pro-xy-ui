//! "Setup…": the proxy's address and how to point a browser or app at it.

use std::net::IpAddr;

use eframe::egui;

use super::App;
use crate::control::Status;

#[derive(Default)]
pub struct SetupState {
    pub open: bool,
}

/// The port and whether other machines may connect: the running proxy's, else the config's.
fn address(app: &App) -> (u16, bool, bool) {
    match &app.control.status {
        Status::Running { port, open } => (*port, *open, true),
        _ => match app.control.config() {
            Ok(Some(c)) => (c.port(), c.listen_all(), false),
            _ => (pro_xy::config::DEFAULT_PORT, false, false),
        },
    }
}

/// This machine's address on its network (the one its default route uses), if it has one.
/// Nothing is sent: connecting a UDP socket only picks the route.
pub fn network_address() -> Option<IpAddr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?; // TEST-NET-1, never routed anywhere real
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
}

/// The lines to copy for the command line.
pub fn shell_lines(port: u16) -> (String, String) {
    let url = format!("http://localhost:{port}");
    (
        format!("export http_proxy={url} https_proxy={url}"),
        format!("curl -x {url} http://example.com/"),
    )
}

fn copy_row(app: &mut App, ui: &mut egui::Ui, text: &str, what: &str) {
    ui.horizontal(|ui| {
        ui.add(egui::Label::new(egui::RichText::new(text).monospace()).wrap());
        if ui.small_button("Copy").clicked() {
            app.copy(ui.ctx(), what, text.to_owned());
        }
    });
}

pub fn dialog(app: &mut App, ctx: &egui::Context) {
    if !app.setup.open {
        return;
    }
    let (port, open, running) = address(app);
    let local = format!("http://localhost:{port}");
    let mut close = false;
    let modal = egui::Modal::new(egui::Id::unique("setup")).show(ctx, |ui| {
        ui.set_width(560.0);
        ui.heading("Use the proxy");
        ui.add_space(4.0);
        if !running {
            ui.colored_label(
                egui::Color32::from_rgb(214, 158, 46),
                "The proxy is stopped: press Start in the top bar first.",
            );
        }
        ui.label(egui::RichText::new("Proxy address").strong());
        copy_row(app, ui, &local, "proxy address");
        if open {
            match network_address() {
                Some(ip) => {
                    ui.label("From other machines on your network:");
                    let remote = format!("http://{ip}:{port}");
                    copy_row(app, ui, &remote, "network address");
                }
                None => {
                    ui.weak("Other machines may connect, but this machine has no network address.");
                }
            }
        } else {
            ui.weak(
                "Only this machine can use it. To let others, tick \"Let other machines use the \
                 proxy\" in the Open… menu.",
            );
        }
        ui.add_space(8.0);
        ui.label(egui::RichText::new("Firefox").strong());
        ui.label(format!(
            "Settings > General > Network Settings > Settings… > Manual proxy configuration: \
             HTTP Proxy localhost, Port {port}, and tick \"Also use this proxy for HTTPS\"."
        ));
        ui.add_space(6.0);
        ui.label(egui::RichText::new("Chrome, Chromium, Edge").strong());
        ui.label(format!(
            "They use the system proxy. On GNOME: Settings > Network > Network Proxy > Manual, \
             with HTTP and HTTPS proxy localhost and port {port}. Or start one browser with it:"
        ));
        copy_row(
            app,
            ui,
            &format!("chromium --proxy-server={local}"),
            "browser command",
        );
        ui.add_space(6.0);
        ui.label(egui::RichText::new("Command line and other apps").strong());
        let (export, test) = shell_lines(port);
        copy_row(app, ui, &export, "proxy variables");
        ui.label("Then check it works (the request shows up in the list):");
        copy_row(app, ui, &test, "test command");
        ui.add_space(6.0);
        ui.label(egui::RichText::new("HTTPS decryption").strong());
        let decrypt = app
            .control
            .config()
            .ok()
            .flatten()
            .is_some_and(|c| c.decrypt_https());
        let ca_path = pro_xy::tls::ca_cert_path(&app.home);
        if ca_path.is_file() {
            ui.label("CA certificate (import this into your browser's Authorities to trust decrypted HTTPS):");
            let ca_str = ca_path.display().to_string();
            copy_row(app, ui, &ca_str, "CA certificate path");
            copy_row(
                app,
                ui,
                &format!("curl --cacert \"{ca_str}\" -x {local} https://example.com/"),
                "HTTPS curl command",
            );
        } else {
            ui.horizontal(|ui| {
                ui.weak("No CA certificate yet.");
                if ui.small_button("Generate CA").clicked() {
                    match pro_xy::tls::CertAuthority::load_or_create(&app.home) {
                        Ok(_) => app.flash(format!("Generated CA at {}", ca_path.display())),
                        Err(e) => app.flash(format!("Couldn't generate CA: {e}")),
                    }
                }
            });
        }
        ui.add_space(6.0);
        ui.label(egui::RichText::new("Good to know").strong());
        if decrypt {
            ui.label(
                "• HTTPS decryption is on: https:// requests are decrypted with your local CA and \
                 appear in the list; rules (URL replace, auto responder…) apply to them.",
            );
        } else {
            ui.label(
                "• HTTPS sites pass through encrypted as CONNECT rows. Tick \"Decrypt HTTPS \
                 traffic\" in Open… (and trust the CA above) to inspect and rewrite https://.",
            );
        }
        ui.label(
            "• Browsers don't send localhost requests through a proxy by default. Point the \
             browser at the real address and let URL replace send it to localhost.",
        );
        ui.separator();
        if ui.button("Close").clicked() {
            close = true;
        }
    });
    if close || modal.should_close() {
        app.setup.open = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_lines_use_the_port() {
        let (export, test) = shell_lines(8123);
        assert_eq!(
            export,
            "export http_proxy=http://localhost:8123 https_proxy=http://localhost:8123"
        );
        assert_eq!(test, "curl -x http://localhost:8123 http://example.com/");
    }

    #[test]
    fn the_network_address_is_never_loopback() {
        if let Some(ip) = network_address() {
            assert!(!ip.is_loopback() && !ip.is_unspecified(), "{ip}");
        }
    }
}
