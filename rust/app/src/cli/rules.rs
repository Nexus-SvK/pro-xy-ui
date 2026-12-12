//! `pro-xy-native rules`: list, add, remove, switch on and off, and check the rules in
//! ~/.pro-xyrc.json. A running proxy applies the saved file within a second (ADR-019), so this
//! works the same with or without a proxy running, and over SSH.

use std::path::Path;
use std::process::ExitCode;

use pro_xy::config::{self, Config, truthy};
use pro_xy::plugins::check::{self, Problem};
use serde_json::{Map, Value, json};

use super::Args;

/// A kind of rule: its name on the command line, its plugin and list, and its options.
struct Kind {
    name: &'static str,
    aliases: &'static [&'static str],
    plugin: &'static str,
    items: &'static str,
    /// (option, key in the rule, required, a number)
    fields: &'static [(&'static str, &'static str, bool, bool)],
    /// Switches that set a key to true.
    switches: &'static [(&'static str, &'static str)],
    describe: fn(&Map<String, Value>) -> String,
}

fn s(rule: &Map<String, Value>, key: &str) -> String {
    match rule.get(key) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(v)) => v.clone(),
        Some(other) => other.to_string(),
    }
}

const KINDS: [Kind; 5] = [
    Kind {
        name: "url-replace",
        aliases: &["url"],
        plugin: "pro-xy-url-replace",
        items: "replaces",
        fields: &[
            ("pattern", "pattern", true, false),
            ("replacement", "replacement", false, false),
            ("name", "name", false, false),
        ],
        switches: &[],
        describe: |r| {
            let name = s(r, "name");
            let main = format!("{} -> {}", s(r, "pattern"), s(r, "replacement"));
            if name.is_empty() {
                main
            } else {
                format!("{name}: {main}")
            }
        },
    },
    Kind {
        name: "auto-respond",
        aliases: &["auto", "auto-responder"],
        plugin: "pro-xy-auto-responder",
        items: "responses",
        fields: &[
            ("url-pattern", "urlPattern", true, false),
            ("target", "target", true, false),
            ("status", "status", false, true),
            ("method", "method", false, false),
        ],
        switches: &[],
        describe: |r| {
            let method = s(r, "method");
            let status = s(r, "status");
            format!(
                "{}{} -> {}{}",
                if method.is_empty() {
                    String::new()
                } else {
                    format!("{method} ")
                },
                s(r, "urlPattern"),
                s(r, "target"),
                if status.is_empty() {
                    String::new()
                } else {
                    format!(" ({status})")
                }
            )
        },
    },
    Kind {
        name: "delay",
        aliases: &[],
        plugin: "pro-xy-delay",
        items: "rules",
        fields: &[
            ("url-pattern", "urlPattern", true, false),
            ("delay", "delay", true, true),
        ],
        switches: &[],
        describe: |r| format!("{} +{} ms", s(r, "urlPattern"), s(r, "delay")),
    },
    Kind {
        name: "header-replace",
        aliases: &["header"],
        plugin: "pro-xy-header-replace",
        items: "replaces",
        fields: &[
            ("url-pattern", "urlPattern", false, false),
            ("header", "header", true, false),
            ("pattern", "pattern", false, false),
            ("replacement", "replacement", false, false),
        ],
        switches: &[("request", "request"), ("response", "response")],
        describe: |r| {
            let sides: Vec<&str> = [("request", "request"), ("response", "response")]
                .into_iter()
                .filter(|(k, _)| truthy(r.get(*k)))
                .map(|(_, w)| w)
                .collect();
            format!(
                "{}: {} -> {} on {} ({})",
                s(r, "header"),
                s(r, "pattern"),
                s(r, "replacement"),
                if sides.is_empty() {
                    "nothing".to_owned()
                } else {
                    sides.join(" and ")
                },
                if s(r, "urlPattern").is_empty() {
                    "any URL".to_owned()
                } else {
                    s(r, "urlPattern")
                }
            )
        },
    },
    Kind {
        name: "cookie-replace",
        aliases: &["cookie"],
        plugin: "pro-xy-cookie-replace",
        items: "replaces",
        fields: &[
            ("url-pattern", "urlPattern", false, false),
            ("pattern", "pattern", false, false),
            ("replacement", "replacement", false, false),
        ],
        switches: &[],
        describe: |r| {
            format!(
                "{} -> {} ({})",
                s(r, "pattern"),
                s(r, "replacement"),
                s(r, "urlPattern")
            )
        },
    },
];

fn kind(name: &str) -> Result<&'static Kind, String> {
    KINDS
        .iter()
        .find(|k| k.name == name || k.aliases.contains(&name))
        .ok_or_else(|| {
            format!(
                "no rule kind {name:?}: use {}",
                KINDS.iter().map(|k| k.name).collect::<Vec<_>>().join(", ")
            )
        })
}

pub fn help() -> String {
    let mut out = String::from(
        "pro-xy-native rules                     list every rule, numbered, with problems
pro-xy-native rules list [KIND]          the same, for one kind
pro-xy-native rules check                exit 1 if a rule won't work as meant (for CI)
pro-xy-native rules add KIND OPTIONS [--first] [--force]
pro-xy-native rules remove KIND N
pro-xy-native rules enable|disable KIND [N]   one rule, or the whole kind
pro-xy-native rules forwarded-headers on|off  replaced requests carry the browser's address
                                         as X-Forwarded-Host/-Proto/-Port (OAuth2 logins)

Kinds and their options (* required):\n",
    );
    for k in &KINDS {
        let mut opts: Vec<String> = k
            .fields
            .iter()
            .map(|(o, _, req, num)| {
                format!(
                    "--{o}{}{}",
                    if *num { " N" } else { " TEXT" },
                    if *req { "*" } else { "" }
                )
            })
            .collect();
        opts.extend(k.switches.iter().map(|(o, _)| format!("--{o}")));
        out.push_str(&format!("  {:<15} {}\n", k.name, opts.join("  ")));
    }
    out.push_str(
        "\nA rule the proxy would skip (a broken pattern, say) is refused unless --force.
A running pro-xy applies the change within a second.",
    );
    out
}

fn load(home: &Path) -> Result<Value, String> {
    match config::load(home, false) {
        Ok(Some(c)) => Ok(c.value().clone()),
        Ok(None) => Err(format!(
            "there is no {} yet: start pro-xy once (`pro-xy-native --headless`) to create it",
            config::config_path(home).display()
        )),
        Err(e) => Err(e.to_string()),
    }
}

fn save(home: &Path, value: Value) -> Result<(), String> {
    let config = Config::from_value(value).map_err(|e| e.to_owned())?;
    config::save(home, &config).map_err(|e| e.to_string())
}

/// The kind's list in `config`, created when missing.
fn items_mut<'a>(config: &'a mut Value, k: &Kind) -> Result<&'a mut Vec<Value>, String> {
    let root = config
        .as_object_mut()
        .ok_or("the config is not a JSON object")?;
    let section = root
        .entry(k.plugin)
        .or_insert_with(|| json!({"disabled": false}));
    let section = section
        .as_object_mut()
        .ok_or_else(|| format!("\"{}\" is not an object", k.plugin))?;
    let items = section.entry(k.items).or_insert_with(|| json!([]));
    items
        .as_array_mut()
        .ok_or_else(|| format!("\"{}\".\"{}\" is not a list", k.plugin, k.items))
}

fn not_loaded_note(config: &Value, k: &Kind) -> Option<String> {
    let loaded = config
        .get("plugins")
        .and_then(Value::as_array)
        .is_some_and(|p| p.iter().any(|x| x.as_str() == Some(k.plugin)));
    (!loaded).then(|| {
        format!(
            "note: {} is not in the config's \"plugins\", so its rules have no effect",
            k.plugin
        )
    })
}

fn problem_text(p: &Problem) -> String {
    format!("this rule {}", p.message)
}

/// Builds a rule of kind `k` from the options in `a`.
fn rule_from(a: &Args, k: &Kind) -> Result<Map<String, Value>, String> {
    let mut rule = Map::new();
    for (opt, key, required, number) in k.fields {
        match a.get(opt) {
            Some(v) if *number => {
                let n: u64 = v
                    .parse()
                    .map_err(|_| format!("--{opt} {v}: a whole number, 0 or more"))?;
                rule.insert((*key).into(), n.into());
            }
            Some(v) => {
                let v = if *key == "method" {
                    v.to_ascii_uppercase()
                } else {
                    v.to_owned()
                };
                rule.insert((*key).into(), v.into());
            }
            None if *required => return Err(format!("{} needs --{opt}", k.name)),
            None => {}
        }
    }
    for (opt, key) in k.switches {
        if a.has(opt) {
            rule.insert((*key).into(), true.into());
        }
    }
    rule.insert("disabled".into(), false.into());
    Ok(rule)
}

fn list(config: &Value, only: Option<&Kind>, out: &mut String) {
    let problems = check::problems(config);
    for k in KINDS
        .iter()
        .filter(|k| only.is_none_or(|o| o.name == k.name))
    {
        let Some(section) = config.get(k.plugin) else {
            if only.is_some() {
                out.push_str(&format!("{} ({}): no section yet\n", k.name, k.plugin));
            }
            continue;
        };
        let on = !truthy(section.get("disabled"));
        let rules = section
            .get(k.items)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        out.push_str(&format!(
            "{} ({}): {}, {} {}\n",
            k.name,
            k.plugin,
            if on { "on" } else { "off" },
            rules.len(),
            if rules.len() == 1 { "rule" } else { "rules" }
        ));
        if let Some(note) = not_loaded_note(config, k) {
            out.push_str(&format!("  {note}\n"));
        }
        if k.plugin == "pro-xy-url-replace" && truthy(section.get("forwardedHeaders")) {
            out.push_str("  sends X-Forwarded-Host/-Proto/-Port with the original address\n");
        }
        for p in problems
            .iter()
            .filter(|p| p.plugin == k.plugin && p.rule.is_none())
        {
            out.push_str(&format!("  ⚠ the section {}\n", p.message));
        }
        for (i, rule) in rules.iter().enumerate() {
            let text = rule
                .as_object()
                .map_or_else(|| rule.to_string(), |r| (k.describe)(r));
            let state = if truthy(rule.get("disabled")) {
                "off"
            } else {
                "on "
            };
            out.push_str(&format!("  {:>2}. [{state}] {text}\n", i + 1));
            for p in problems
                .iter()
                .filter(|p| p.plugin == k.plugin && p.rule == Some(i))
            {
                out.push_str(&format!("      ⚠ {}\n", problem_text(p)));
            }
        }
    }
}

/// The rule number `n` (1-based) of the kind, as an index.
fn index(n: Option<&String>, len: usize, k: &Kind) -> Result<usize, String> {
    let n: usize = n
        .ok_or_else(|| format!("which {} rule? Give its number from `rules list`", k.name))?
        .parse()
        .map_err(|_| "the rule number must be a whole number".to_owned())?;
    if n == 0 || n > len {
        return Err(format!(
            "{} has {len} {}; there is no rule {n}",
            k.name,
            if len == 1 { "rule" } else { "rules" }
        ));
    }
    Ok(n - 1)
}

/// What a `rules` command printed: its answer, notes and warnings, and whether it succeeded.
pub struct Outcome {
    pub out: String,
    pub notes: String,
    pub ok: bool,
}

pub fn run(args: &[String], home: &Path) -> Result<ExitCode, String> {
    let o = execute(args, home)?;
    print!("{}", o.out);
    eprint!("{}", o.notes);
    Ok(if o.ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// Runs a `rules` command without printing (for `pro-xy-native mcp`, ADR-024).
pub fn execute(args: &[String], home: &Path) -> Result<Outcome, String> {
    let mut out = String::new();
    let mut notes = String::new();
    let ok = execute_into(args, home, &mut out, &mut notes)?;
    Ok(Outcome { out, notes, ok })
}

fn execute_into(
    args: &[String],
    home: &Path,
    out: &mut String,
    notes: &mut String,
) -> Result<bool, String> {
    use std::fmt::Write as _;
    macro_rules! say {
        ($($a:tt)*) => {{ let _ = writeln!(out, $($a)*); }};
    }
    macro_rules! note {
        ($($a:tt)*) => {{ let _ = writeln!(notes, $($a)*); }};
    }
    let all_switches: Vec<&str> = KINDS
        .iter()
        .flat_map(|k| k.switches.iter().map(|(o, _)| *o))
        .chain(["first", "force", "help"])
        .collect();
    let a = Args::parse(args, &all_switches)?;
    if a.has("help") || a.words.first().map(String::as_str) == Some("help") {
        say!("{}", help());
        return Ok(true);
    }
    let action = a.words.first().map_or("list", String::as_str);
    let mut config = load(home)?;
    match action {
        "list" => {
            let only = a.words.get(1).map(|w| kind(w)).transpose()?;
            let mut text = String::new();
            list(&config, only, &mut text);
            if text.is_empty() {
                text =
                    "No rules yet. Add one with `pro-xy-native rules add …` (see --help).\n".into();
            }
            out.push_str(&text);
            Ok(true)
        }
        "check" => {
            let problems = check::problems(&config);
            if problems.is_empty() {
                say!("All rules look fine.");
                return Ok(true);
            }
            for p in &problems {
                match p.rule {
                    Some(i) => say!("{} rule {}: {}", p.plugin, i + 1, p.message),
                    None => say!("{}: {}", p.plugin, p.message),
                }
            }
            Ok(false)
        }
        "add" => {
            let k = kind(
                a.words
                    .get(1)
                    .ok_or("add which kind of rule? (see --help)")?,
            )?;
            let known: Vec<&str> = k
                .fields
                .iter()
                .map(|(o, _, _, _)| *o)
                .chain(k.switches.iter().map(|(o, _)| *o))
                .chain(["first", "force"])
                .collect();
            if let Some(bad) = a.unknown(&known) {
                return Err(format!("{} has no option {bad} (see --help)", k.name));
            }
            let rule = rule_from(&a, k)?;
            let problems = check::rule_problems(k.plugin, &Value::Object(rule.clone()));
            if !a.has("force") && problems.iter().any(|p| p.skipped) {
                let why: Vec<String> = problems.iter().map(problem_text).collect();
                return Err(format!(
                    "not added: {}. Add --force to save it anyway.",
                    why.join("; ")
                ));
            }
            if k.name == "auto-respond"
                && let Some(t) = rule.get("target").and_then(Value::as_str)
            {
                let path = if Path::new(t).is_absolute() {
                    Path::new(t).to_owned()
                } else {
                    config::auto_respond_dir(home).join(t)
                };
                if !path.exists() {
                    note!(
                        "note: there is no file at {} yet; the rule is skipped until there is",
                        path.display()
                    );
                }
            }
            let items = items_mut(&mut config, k)?;
            let at = if a.has("first") { 0 } else { items.len() };
            items.insert(at, Value::Object(rule.clone()));
            for p in problems.iter().filter(|p| !p.skipped || a.has("force")) {
                note!("warning: {}", problem_text(p));
            }
            if let Some(note) = not_loaded_note(&config, k) {
                note!("{note}");
            }
            save(home, config)?;
            say!("Added {} rule {}: {}", k.name, at + 1, (k.describe)(&rule));
            Ok(true)
        }
        "remove" | "delete" => {
            let k = kind(a.words.get(1).ok_or("remove which kind of rule?")?)?;
            let items = items_mut(&mut config, k)?;
            let i = index(a.words.get(2), items.len(), k)?;
            let gone = items.remove(i);
            save(home, config)?;
            let text = gone
                .as_object()
                .map_or_else(|| gone.to_string(), |r| (k.describe)(r));
            say!("Removed {} rule {}: {text}", k.name, i + 1);
            Ok(true)
        }
        "enable" | "disable" => {
            let on = action == "enable";
            let k = kind(
                a.words
                    .get(1)
                    .ok_or(format!("{action} which kind of rule?"))?,
            )?;
            if a.words.get(2).is_none() {
                // The whole kind: the section's "disabled".
                items_mut(&mut config, k)?;
                config[k.plugin]["disabled"] = (!on).into();
                save(home, config)?;
                say!("{} {}d", k.name, action);
                if let Some(note) = not_loaded_note(&load(home)?, k) {
                    note!("{note}");
                }
                return Ok(true);
            }
            let items = items_mut(&mut config, k)?;
            let i = index(a.words.get(2), items.len(), k)?;
            if let Some(r) = items[i].as_object_mut() {
                r.insert("disabled".into(), (!on).into());
            }
            save(home, config)?;
            say!("{} rule {} {}d", k.name, i + 1, action);
            Ok(true)
        }
        "forwarded-headers" => {
            let on = match a.words.get(1).map(String::as_str) {
                Some("on") => true,
                Some("off") => false,
                _ => return Err("forwarded-headers on or off?".into()),
            };
            let k = kind("url-replace")?;
            items_mut(&mut config, k)?;
            config[k.plugin]["forwardedHeaders"] = on.into();
            save(home, config)?;
            say!(
                "Replaced requests {} X-Forwarded-Host/-Proto/-Port.",
                if on { "now carry" } else { "no longer carry" }
            );
            Ok(true)
        }
        other => Err(format!("unknown action {other:?}\n\n{}", help())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home_with(config: Value) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        save(dir.path(), config).unwrap();
        dir
    }

    fn rules(home: &Path, args: &[&str]) -> Result<ExitCode, String> {
        let args: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
        run(&args, home)
    }

    fn ok(home: &Path, args: &[&str]) {
        assert!(rules(home, args).unwrap() == ExitCode::SUCCESS, "{args:?}");
    }

    fn saved(home: &Path) -> Value {
        load(home).unwrap()
    }

    #[test]
    fn switches_forwarded_headers_on_and_off() {
        let dir = home_with(json!({"plugins": ["pro-xy-url-replace"]}));
        let h = dir.path();
        ok(h, &["forwarded-headers", "on"]);
        assert_eq!(saved(h)["pro-xy-url-replace"]["forwardedHeaders"], true);
        let mut out = String::new();
        list(&saved(h), None, &mut out);
        assert!(out.contains("X-Forwarded-Host"), "{out}");
        ok(h, &["forwarded-headers", "off"]);
        assert_eq!(saved(h)["pro-xy-url-replace"]["forwardedHeaders"], false);
        assert!(rules(h, &["forwarded-headers", "maybe"]).is_err());
    }

    #[test]
    fn adds_lists_switches_and_removes_rules() {
        let dir = home_with(json!({"plugins": ["pro-xy-url-replace", "pro-xy-delay"]}));
        let h = dir.path();
        ok(
            h,
            &[
                "add",
                "url",
                "--pattern",
                "//prod/",
                "--replacement",
                "//dev/",
                "--name",
                "dev",
            ],
        );
        ok(
            h,
            &["add", "delay", "--url-pattern", "/slow", "--delay", "1500"],
        );
        ok(h, &["add", "url-replace", "--pattern", "^x", "--first"]);
        let c = saved(h);
        let replaces = &c["pro-xy-url-replace"]["replaces"];
        assert_eq!(replaces[0]["pattern"], "^x", "--first puts it first");
        assert_eq!(replaces[1]["name"], "dev");
        assert_eq!(c["pro-xy-delay"]["rules"][0]["delay"], 1500);
        // Written the way pro-xy writes it: tabs.
        let text = std::fs::read_to_string(config::config_path(h)).unwrap();
        assert!(text.contains("\n\t\"pro-xy-url-replace\""), "{text}");

        let mut out = String::new();
        list(&c, None, &mut out);
        assert!(
            out.contains("url-replace (pro-xy-url-replace): on, 2 rules"),
            "{out}"
        );
        assert!(out.contains("2. [on ] dev: //prod/ -> //dev/"), "{out}");
        assert!(out.contains("1. [on ] /slow +1500 ms"), "{out}");

        ok(h, &["disable", "url", "2"]);
        assert_eq!(
            saved(h)["pro-xy-url-replace"]["replaces"][1]["disabled"],
            true
        );
        ok(h, &["disable", "delay"]);
        assert_eq!(saved(h)["pro-xy-delay"]["disabled"], true);
        ok(h, &["remove", "url", "1"]);
        assert_eq!(saved(h)["pro-xy-url-replace"]["replaces"][0]["name"], "dev");
        assert!(
            rules(h, &["remove", "url", "5"])
                .unwrap_err()
                .contains("there is no rule 5")
        );
    }

    #[test]
    fn refuses_rules_the_proxy_would_skip_unless_forced() {
        let dir = home_with(json!({"plugins": ["pro-xy-auto-responder"]}));
        let h = dir.path();
        let err = rules(h, &["add", "delay", "--url-pattern", "(", "--delay", "5"]).unwrap_err();
        assert!(err.contains("not a valid regular expression"), "{err}");
        assert!(saved(h).get("pro-xy-delay").is_none(), "nothing saved");
        ok(
            h,
            &[
                "add",
                "delay",
                "--url-pattern",
                "(",
                "--delay",
                "5",
                "--force",
            ],
        );
        assert_eq!(saved(h)["pro-xy-delay"]["rules"][0]["urlPattern"], "(");
        // check: exit 1 while a rule has a problem.
        assert_eq!(rules(h, &["check"]).unwrap(), ExitCode::FAILURE);
        assert!(
            rules(h, &["add", "auto", "--target", "a.json"])
                .unwrap_err()
                .contains("needs --url-pattern")
        );
        assert!(
            rules(
                h,
                &["add", "delay", "--url-pattern", "x", "--delay", "soon"]
            )
            .unwrap_err()
            .contains("whole number")
        );
        assert!(
            rules(h, &["add", "nope"])
                .unwrap_err()
                .contains("no rule kind")
        );
        assert!(
            rules(h, &["add", "url", "--pattern", "a", "--target", "b"])
                .unwrap_err()
                .contains("no option --target")
        );
    }
}
