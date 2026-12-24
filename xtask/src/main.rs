//! Build guardrails: crate layers and the wasm-safe package list.
//!
//! Run with `cargo xtask layers`, `cargo xtask wasm`, or `cargo xtask ci`
//! (both). The layer rule is the one from the Craft suite study: only the
//! app crate may touch UI/windowing crates, and a crate may only depend on
//! workspace crates in strictly lower tiers. `refdesk-core` additionally
//! depends on no workspace crate at all, which keeps it wasm-safe.

use std::collections::BTreeMap;
use std::process::exit;

/// Crates only the app (`refdesk`) may depend on.
const UI_CRATES: &[&str] = &[
    "egui",
    "eframe",
    "egui-wgpu",
    "winit",
    "rfd",
    "egui_kittest",
];

/// Packages that must keep compiling for wasm32. Grow this list as tiers
/// land — never shrink it to make a break pass. Excluded on purpose:
/// `refdesk` (desktop shell), `refdesk-pur` (bundled SQLite C build;
/// v1 reads still work on wasm, v2 fails cleanly), and the stub crates
/// `refdesk-media` / `refdesk-model` until they hold real code.
const WASM_PACKAGES: &[&str] = &[
    "refdesk-core",
    "refdesk-text",
    "refdesk-render",
    "refdesk-figure",
    "refdesk-cutout",
    "refdesk-mcp",
    "refdesk-canvas",
    "refdesk-engine",
    "refdesk-ui",
    "refdesk-web",
];

/// The ones that run in the page, not only compile. There std has no clock and no
/// threads, and what asks for them panics: `xtask/page/clippy.toml` lists it.
const PAGE_PACKAGES: &[&str] = &[
    "refdesk-core",
    "refdesk-text",
    "refdesk-render",
    "refdesk-canvas",
    "refdesk-ui",
    "refdesk-web",
];

/// Tier per workspace crate. A crate may depend only on lower tiers.
fn tier(name: &str) -> Option<u8> {
    Some(match name {
        "refdesk-core" => 0,
        "refdesk-text" | "refdesk-pur" | "refdesk-figure" | "refdesk-cutout" | "refdesk-mcp"
        | "refdesk-media" => 1,
        "refdesk-render" | "refdesk-model" => 2,
        "refdesk-canvas" => 3,
        "refdesk-engine" | "refdesk-ui" => 4,
        "refdesk" | "refdesk-web" => 5,
        _ => return None,
    })
}

fn main() {
    let arg = std::env::args().nth(1).unwrap_or_default();
    let ok = match arg.as_str() {
        "layers" => cmd_layers(),
        "wasm" => cmd_wasm(),
        "ci" => cmd_layers() && cmd_wasm(),
        _ => {
            eprintln!("usage: cargo xtask <layers|wasm|ci>");
            exit(2);
        }
    };
    if !ok {
        exit(1);
    }
}

fn cmd_layers() -> bool {
    let out = std::process::Command::new("cargo")
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .output()
        .expect("cargo metadata");
    if !out.status.success() {
        eprint!("{}", String::from_utf8_lossy(&out.stderr));
        return false;
    }
    let meta: serde_json::Value = serde_json::from_slice(&out.stdout).expect("metadata json");
    let mut graph: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for pkg in meta["packages"].as_array().expect("packages") {
        let name = pkg["name"].as_str().expect("package name");
        if tier(name).is_none() {
            continue; // xtask itself and any future host tool
        }
        let deps: Vec<String> = pkg["dependencies"]
            .as_array()
            .expect("dependencies")
            .iter()
            // Dev-dependencies do not ship in the crate; the app's tests may
            // use egui_kittest without making the crate a UI crate.
            .filter(|d| d["kind"].as_str() != Some("dev"))
            .map(|d| d["name"].as_str().expect("dep name").to_string())
            .collect();
        graph.insert(name.to_string(), deps);
    }
    match check_layers(&graph) {
        Ok(()) => {
            println!("layers ok ({} crates)", graph.len());
            true
        }
        Err(problems) => {
            for p in &problems {
                eprintln!("layer violation: {p}");
            }
            false
        }
    }
}

fn check_layers(graph: &BTreeMap<String, Vec<String>>) -> Result<(), Vec<String>> {
    let mut problems = Vec::new();
    for (name, deps) in graph {
        let own = tier(name).expect("tiered crate");
        for dep in deps {
            // The app may use every UI crate; the shared widget crate may
            // use egui/egui-wgpu but never eframe, winit or rfd.
            let ui_ok = matches!(name.as_str(), "refdesk" | "refdesk-web")
                || (name == "refdesk-ui" && matches!(dep.as_str(), "egui" | "egui-wgpu"));
            if UI_CRATES.contains(&dep.as_str()) && !ui_ok {
                problems.push(format!("{name} depends on UI crate {dep}"));
            }
            if let Some(dep_tier) = tier(dep)
                && dep_tier >= own
            {
                problems.push(format!(
                    "{name} (tier {own}) depends on {dep} (tier {dep_tier})"
                ));
            }
        }
        if name == "refdesk-core" {
            for dep in deps {
                if tier(dep).is_some() {
                    problems.push(format!("refdesk-core depends on workspace crate {dep}"));
                }
            }
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

fn cmd_wasm() -> bool {
    let mut ok = true;
    for pkg in WASM_PACKAGES {
        let status = std::process::Command::new("cargo")
            .args(["check", "--target", "wasm32-unknown-unknown", "-p", pkg])
            .status()
            .expect("cargo check");
        if !status.success() {
            eprintln!("wasm check failed for {pkg}");
            ok = false;
        }
    }
    let rules = concat!(env!("CARGO_MANIFEST_DIR"), "/page");
    let packages = PAGE_PACKAGES.iter().flat_map(|p| ["-p", p]);
    let status = std::process::Command::new("cargo")
        .env("CLIPPY_CONF_DIR", rules)
        .args(["clippy", "--target", "wasm32-unknown-unknown"])
        .args(packages)
        .args(["--", "-D", "clippy::disallowed_methods"])
        .status()
        .expect("cargo clippy");
    if !status.success() {
        eprintln!("this would stop the page, or clippy failed");
        ok = false;
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_crate_below_the_app_fails() {
        let graph: BTreeMap<String, Vec<String>> = BTreeMap::from([
            ("refdesk-core".into(), vec!["serde".into(), "egui".into()]),
            ("refdesk".into(), vec!["egui".into(), "refdesk-core".into()]),
        ]);
        let problems = check_layers(&graph).unwrap_err();
        assert!(
            problems.iter().any(|p| p.contains("UI crate egui")),
            "{problems:?}"
        );
    }

    #[test]
    fn upward_workspace_dependency_fails() {
        let graph: BTreeMap<String, Vec<String>> = BTreeMap::from([
            ("refdesk-core".into(), vec!["refdesk-engine".into()]),
            ("refdesk-engine".into(), vec!["refdesk-core".into()]),
        ]);
        assert!(check_layers(&graph).is_err());
    }

    #[test]
    fn clean_graph_passes() {
        let graph: BTreeMap<String, Vec<String>> = BTreeMap::from([
            ("refdesk-core".into(), vec!["serde".into()]),
            ("refdesk-engine".into(), vec!["refdesk-core".into()]),
            (
                "refdesk-ui".into(),
                vec!["egui".into(), "refdesk-canvas".into()],
            ),
            (
                "refdesk".into(),
                vec!["eframe".into(), "refdesk-engine".into()],
            ),
        ]);
        assert!(check_layers(&graph).is_ok());
    }
}
