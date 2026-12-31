//! Classic and Hyprland 0.56 Lua `hyprctl dispatch` argv.
//!
//! Lua names come from the dispatcher bindings, not from guessing:
//! `hyprwm/Hyprland` `src/config/lua/bindings/LuaBindingsDispatchers.cpp`
//! and the wiki page `configuring/core/dispatchers.md`.
//! `hyprctl` wraps the one argument as `return hl.dispatch(<expr>)`, so the
//! argv element is the `hl.dsp...` expression itself.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Classic,
    Lua,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DispatchReport {
    pub dialect: Dialect,
    pub detail: String,
}

/// Signals for one extract-time probe. The self-test is `hl.dsp.no_op()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeSignals {
    pub hyprctl: bool,
    pub version_ok: bool,
    pub version: String,
    pub lua_config: bool,
    pub config_provider: String,
    /// Exit status of `hyprctl dispatch hl.dsp.no_op()`. `None` when it did not run.
    pub noop_exit: Option<i32>,
}

pub fn decide_dialect(signals: &ProbeSignals) -> DispatchReport {
    if !signals.hyprctl {
        return DispatchReport {
            dialect: Dialect::Classic,
            detail: "classic; hyprctl absent".into(),
        };
    }
    let version = if signals.version.is_empty() {
        "unknown".to_string()
    } else {
        signals.version.clone()
    };
    let provider = if signals.config_provider.is_empty() {
        "unknown".to_string()
    } else {
        signals.config_provider.clone()
    };
    match signals.noop_exit {
        Some(0) => DispatchReport {
            dialect: Dialect::Lua,
            detail: format!(
                "lua; version {version}; configProvider {provider}; hl.dsp.no_op() exit 0"
            ),
        },
        Some(code) if signals.lua_config || provider == "lua" => DispatchReport {
            dialect: Dialect::Classic,
            detail: format!("classic; lua config seen; hl.dsp.no_op() exit {code}; fell back"),
        },
        Some(code) if signals.version_ok => DispatchReport {
            dialect: Dialect::Classic,
            detail: format!("classic; hl.dsp.no_op() exit {code}; hyprctl version -j ok"),
        },
        Some(code) => DispatchReport {
            dialect: Dialect::Classic,
            detail: format!("classic; hl.dsp.no_op() exit {code}; hyprctl version -j failed"),
        },
        None => DispatchReport {
            dialect: Dialect::Classic,
            detail: "classic; hl.dsp.no_op() did not run".into(),
        },
    }
}

pub fn unmapped_detail(verb: &str) -> String {
    match verb {
        "togglesplit" => "togglesplit has no hl.dsp function in LuaBindingsDispatchers.cpp".into(),
        "focusmonitor" => {
            "focusmonitor needs a monitor selector; hl.dsp has no no-argument form".into()
        }
        other => format!("{other} has no Hyprland 0.56 Lua dispatcher with the same effect"),
    }
}

/// Argv for one dispatcher. `None` means this dialect has no same-meaning form.
pub fn dispatch_argv(dialect: Dialect, verb: &str, arg: Option<&str>) -> Option<Vec<String>> {
    match dialect {
        Dialect::Classic => {
            let mut argv = vec!["hyprctl".into(), "dispatch".into(), verb.to_string()];
            if let Some(arg) = arg {
                if arg.is_empty() {
                    return None;
                }
                argv.push(arg.to_string());
            }
            Some(argv)
        }
        Dialect::Lua => {
            let expr = lua_expr(verb, arg)?;
            Some(vec!["hyprctl".into(), "dispatch".into(), expr])
        }
    }
}

/// Classic dispatcher name, for either argv shape.
pub fn dispatch_verb(argv: &[String]) -> Option<String> {
    parse(argv).map(|parsed| parsed.verb)
}

/// Workspace id or name from a `workspace` dispatcher. Not a move.
pub fn workspace_token(argv: &[String]) -> Option<String> {
    let parsed = parse(argv)?;
    if parsed.verb == "workspace" {
        parsed.arg
    } else {
        None
    }
}

struct Parsed {
    verb: String,
    arg: Option<String>,
}

fn parse(argv: &[String]) -> Option<Parsed> {
    if argv.first().map(String::as_str) != Some("hyprctl")
        || argv.get(1).map(String::as_str) != Some("dispatch")
    {
        return None;
    }
    let token = argv.get(2)?;
    if is_lua_expr(token) {
        return parse_lua(token);
    }
    Some(Parsed {
        verb: token.clone(),
        arg: argv.get(3).cloned(),
    })
}

fn is_lua_expr(token: &str) -> bool {
    token.contains("hl.dsp") || token.starts_with("hl.")
}

fn parse_lua(expr: &str) -> Option<Parsed> {
    let expr = expr.trim();
    if expr.starts_with("hl.dsp.focus(") {
        if let Some(workspace) = quoted_field(expr, "workspace") {
            return Some(parsed("workspace", Some(workspace)));
        }
        if let Some(direction) = quoted_field(expr, "direction") {
            return Some(parsed("movefocus", Some(short_dir(&direction)?)));
        }
        if let Some(window) = quoted_field(expr, "window") {
            return Some(parsed("focuswindow", Some(window)));
        }
        return None;
    }
    if expr.starts_with("hl.dsp.window.move(") {
        if let Some(direction) = quoted_field(expr, "direction") {
            return Some(parsed("movewindow", Some(short_dir(&direction)?)));
        }
        if let Some(workspace) = quoted_field(expr, "workspace") {
            let verb = if expr.contains("follow = false") {
                "movetoworkspacesilent"
            } else {
                "movetoworkspace"
            };
            return Some(parsed(verb, Some(workspace)));
        }
        return None;
    }
    if expr.starts_with("hl.dsp.window.close(") {
        if let Some(window) = quoted_field(expr, "window") {
            return Some(parsed("closewindow", Some(window)));
        }
        return Some(parsed("killactive", None));
    }
    if expr.starts_with("hl.dsp.window.float(") {
        return Some(parsed("togglefloating", None));
    }
    if expr.starts_with("hl.dsp.window.fullscreen(") {
        return Some(parsed("fullscreen", None));
    }
    if expr.starts_with("hl.dsp.window.cycle_next(") {
        return Some(parsed("cyclenext", None));
    }
    if expr.starts_with("hl.dsp.window.pin(") {
        return Some(parsed("pin", None));
    }
    if expr.starts_with("hl.dsp.window.center(") {
        return Some(parsed("centerwindow", None));
    }
    if expr.starts_with("hl.dsp.dpms(") {
        return Some(parsed("dpms", None));
    }
    None
}

fn parsed(verb: &str, arg: Option<String>) -> Parsed {
    Parsed {
        verb: verb.to_string(),
        arg,
    }
}

fn quoted_field(expr: &str, key: &str) -> Option<String> {
    let needle = format!("{key} = \"");
    let start = expr.find(&needle)? + needle.len();
    let rest = expr.get(start..)?;
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn lua_expr(verb: &str, arg: Option<&str>) -> Option<String> {
    Some(match verb {
        // wiki focus({ workspace }); source dsp_focusWorkspace / hlFocus.
        "workspace" => format!("hl.dsp.focus({{ workspace = \"{}\" }})", lua_string(arg?)?),
        // wiki move({ workspace, follow? }); source dsp_moveToWorkspace.
        // follow defaults to switching with the window (discussion 14205).
        "movetoworkspace" => {
            format!(
                "hl.dsp.window.move({{ workspace = \"{}\" }})",
                lua_string(arg?)?
            )
        }
        // silent is follow == false. source: silent = follow.has_value() && !*follow.
        "movetoworkspacesilent" => format!(
            "hl.dsp.window.move({{ workspace = \"{}\", follow = false }})",
            lua_string(arg?)?
        ),
        // wiki close() is the graceful close and defaults to the active window.
        // kill() is SIGKILL, so it is not killactive.
        "killactive" => "hl.dsp.window.close()".to_string(),
        "closewindow" => format!(
            "hl.dsp.window.close({{ window = \"{}\" }})",
            lua_string(arg?)?
        ),
        // wiki float(), action defaults to toggle.
        "togglefloating" => "hl.dsp.window.float()".to_string(),
        // wiki fullscreen(), action defaults to toggle.
        "fullscreen" => "hl.dsp.window.fullscreen()".to_string(),
        // wiki focus({ direction }). Selectors accept l/r/u/d; the binding
        // error text asks for left/right/up/down, so the expression uses those.
        "movefocus" => format!("hl.dsp.focus({{ direction = \"{}\" }})", long_dir(arg?)?),
        "movewindow" => format!(
            "hl.dsp.window.move({{ direction = \"{}\" }})",
            long_dir(arg?)?
        ),
        // wiki focus({ window }); selectors.md class: regex.
        "focuswindow" => format!("hl.dsp.focus({{ window = \"{}\" }})", lua_string(arg?)?),
        "dpms" => "hl.dsp.dpms()".to_string(),
        "cyclenext" => "hl.dsp.window.cycle_next()".to_string(),
        "pin" => "hl.dsp.window.pin()".to_string(),
        "centerwindow" => "hl.dsp.window.center()".to_string(),
        _ => return None,
    })
}

fn lua_string(value: &str) -> Option<&str> {
    if value.is_empty()
        || value
            .chars()
            .any(|ch| ch == '"' || ch == '\\' || ch.is_control())
    {
        None
    } else {
        Some(value)
    }
}

fn long_dir(arg: &str) -> Option<&'static str> {
    match arg {
        "l" | "left" => Some("left"),
        "r" | "right" => Some("right"),
        "u" | "up" => Some("up"),
        "d" | "down" => Some("down"),
        _ => None,
    }
}

fn short_dir(arg: &str) -> Option<String> {
    match arg {
        "l" | "left" => Some("l".into()),
        "r" | "right" => Some("r".into()),
        "u" | "up" => Some("u".into()),
        "d" | "down" => Some("d".into()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_dialects_round_trip_the_mapped_verbs() {
        let rows = [
            ("workspace", Some("2")),
            ("workspace", Some("Main")),
            ("movetoworkspace", Some("{workspace}")),
            ("movetoworkspacesilent", Some("{workspace}")),
            ("killactive", None),
            ("closewindow", Some("class:{window}")),
            ("togglefloating", None),
            ("fullscreen", None),
            ("movefocus", Some("l")),
            ("movefocus", Some("d")),
            ("movewindow", Some("r")),
            ("focuswindow", Some("class:{window}")),
            ("dpms", None),
            ("cyclenext", None),
            ("pin", None),
            ("centerwindow", None),
        ];
        for dialect in [Dialect::Classic, Dialect::Lua] {
            for (verb, arg) in rows {
                let argv = dispatch_argv(dialect, verb, arg).unwrap();
                assert_eq!(dispatch_verb(&argv).as_deref(), Some(verb));
                if verb == "workspace" {
                    assert_eq!(workspace_token(&argv).as_deref(), arg);
                }
                if verb == "movefocus" || verb == "movewindow" {
                    let parsed = parse(&argv).unwrap();
                    assert_eq!(
                        parsed.arg.as_deref(),
                        Some(if arg == Some("d") {
                            "d"
                        } else if arg == Some("r") {
                            "r"
                        } else {
                            "l"
                        })
                    );
                }
            }
        }
        assert!(dispatch_argv(Dialect::Lua, "togglesplit", None).is_none());
        assert!(dispatch_argv(Dialect::Lua, "focusmonitor", None).is_none());
        let classic = dispatch_argv(Dialect::Classic, "togglesplit", None).unwrap();
        assert_eq!(classic, vec!["hyprctl", "dispatch", "togglesplit"]);
    }

    #[test]
    fn lua_workspace_matches_the_hand_tested_expression() {
        let argv = dispatch_argv(Dialect::Lua, "workspace", Some("2")).unwrap();
        assert_eq!(
            argv,
            vec![
                "hyprctl".to_string(),
                "dispatch".to_string(),
                "hl.dsp.focus({ workspace = \"2\" })".to_string(),
            ]
        );
    }

    #[test]
    fn noop_exit_zero_selects_lua_and_a_failed_probe_stays_classic() {
        let lua = decide_dialect(&ProbeSignals {
            hyprctl: true,
            version_ok: true,
            version: "0.56.2".into(),
            lua_config: true,
            config_provider: "lua".into(),
            noop_exit: Some(0),
        });
        assert_eq!(lua.dialect, Dialect::Lua);
        assert!(lua.detail.contains("hl.dsp.no_op() exit 0"));
        assert!(lua.detail.contains("0.56.2"));

        let classic = decide_dialect(&ProbeSignals {
            hyprctl: true,
            version_ok: true,
            version: "0.56.2".into(),
            lua_config: false,
            config_provider: "classic".into(),
            noop_exit: Some(1),
        });
        assert_eq!(classic.dialect, Dialect::Classic);
        assert!(classic.detail.contains("version -j ok"));

        let fallback = decide_dialect(&ProbeSignals {
            hyprctl: true,
            version_ok: true,
            version: "0.56.2".into(),
            lua_config: true,
            config_provider: "lua".into(),
            noop_exit: Some(1),
        });
        assert_eq!(fallback.dialect, Dialect::Classic);
        assert!(fallback.detail.contains("fell back"));
    }
}
