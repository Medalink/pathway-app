use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

mod ipc;

use wayofexile_core::model::SettingsPatch;
use wayofexile_core::{Error, Workspace};

const USAGE: &str = "usage:
  wayofexile version
  wayofexile scan --game <dir> [--docs <dir>] [--pob <dir>] [--build <id|name>] --out <dir>
  wayofexile status --out <dir>
  wayofexile import-build --out <dir> [--file <path>] [--name <name>] [--profile <name|index>]   (stdin or --file)
  wayofexile parse-item --out <dir>   (item text on stdin)
  wayofexile filter --out <dir> [--write] [--include-base]
  wayofexile export-vetting --out <dir>
  wayofexile ipc --out <dir>   (JSON lines on stdin/stdout for the browser dev host)
  wayofexile ipc --list";

enum CliError {
    Usage(String),
    Runtime(String),
}

impl From<Error> for CliError {
    fn from(err: Error) -> Self {
        Self::Runtime(err.to_string())
    }
}

impl From<io::Error> for CliError {
    fn from(err: io::Error) -> Self {
        Self::Runtime(err.to_string())
    }
}

impl From<serde_json::Error> for CliError {
    fn from(err: serde_json::Error) -> Self {
        Self::Runtime(err.to_string())
    }
}

type CliResult = Result<(), CliError>;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(CliError::Usage(message)) => {
            report(&format!("wayofexile: {message}\n{USAGE}"));
            ExitCode::from(2)
        }
        Err(CliError::Runtime(message)) => {
            report(&format!("wayofexile: {message}"));
            ExitCode::from(1)
        }
    }
}

fn report(message: &str) {
    let mut stderr = io::stderr();
    let _ = writeln!(stderr, "{message}");
}

fn emit(text: &str) -> CliResult {
    let mut stdout = io::stdout();
    writeln!(stdout, "{text}")?;
    Ok(())
}

fn emit_json(value: &serde_json::Value) -> CliResult {
    emit(&serde_json::to_string_pretty(value)?)
}

fn run(args: &[String]) -> CliResult {
    let Some((command, rest)) = args.split_first() else {
        return Err(CliError::Usage("missing command".to_owned()));
    };
    match command.as_str() {
        "version" => {
            parse_flags(rest, &[])?;
            emit(&format!("wayofexile {}", wayofexile_core::VERSION))
        }
        "scan" => scan(rest),
        "status" => status(rest),
        "import-build" => import_build(rest),
        "parse-item" => parse_item(rest),
        "filter" => filter_cmd(rest),
        "export-vetting" => export_vetting(rest),
        "ipc" => ipc::run(rest),
        other => Err(CliError::Usage(format!("unknown command {other}"))),
    }
}

fn parse_flags(args: &[String], allowed: &[&str]) -> Result<HashMap<String, String>, CliError> {
    let mut flags = HashMap::new();
    let mut iter = args.iter();
    while let Some(flag) = iter.next() {
        if !allowed.contains(&flag.as_str()) {
            return Err(CliError::Usage(format!("unexpected argument {flag}")));
        }
        let Some(value) = iter.next() else {
            return Err(CliError::Usage(format!("{flag} needs a value")));
        };
        flags.insert(flag.clone(), value.clone());
    }
    Ok(flags)
}

fn required(flags: &HashMap<String, String>, name: &str) -> Result<String, CliError> {
    flags
        .get(name)
        .cloned()
        .ok_or_else(|| CliError::Usage(format!("{name} is required")))
}

fn absolute(path: &str) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| Path::new(path).to_path_buf())
}

fn absolute_text(path: &str) -> String {
    absolute(path).to_string_lossy().into_owned()
}

fn open_workspace(flags: &HashMap<String, String>) -> Result<Workspace, CliError> {
    let out = required(flags, "--out")?;
    Ok(Workspace::open(absolute(&out))?)
}

fn scan(args: &[String]) -> CliResult {
    let flags = parse_flags(args, &["--game", "--docs", "--pob", "--build", "--out"])?;
    let game = required(&flags, "--game")?;
    let workspace = open_workspace(&flags)?;
    let patch = SettingsPatch {
        game_dir: Some(Some(absolute_text(&game))),
        docs_dir: flags.get("--docs").map(|dir| Some(absolute_text(dir))),
        pob_dir: flags.get("--pob").map(|dir| Some(absolute_text(dir))),
        ..SettingsPatch::default()
    };
    let settings = workspace.update_settings(patch)?;
    let ingest = workspace.ingest_now()?;
    let builds = workspace.refresh_builds()?;
    let selected = workspace.load_progress()?.selected_build_id;
    let pick = match flags.get("--build") {
        Some(wanted) => builds
            .iter()
            .find(|build| build.id == *wanted || build.name.eq_ignore_ascii_case(wanted)),
        None if selected.is_none() => builds.first(),
        None => None,
    };
    if let Some(build) = pick.filter(|build| selected.as_deref() != Some(build.id.as_str())) {
        workspace.select_build(&build.id)?;
    }
    emit_json(&serde_json::json!({
        "settings": settings,
        "ingest": ingest,
        "builds": builds,
        "selectedBuildId": workspace.load_progress()?.selected_build_id,
    }))
}

fn status(args: &[String]) -> CliResult {
    let flags = parse_flags(args, &["--out"])?;
    let workspace = open_workspace(&flags)?;
    workspace.ingest_now()?;
    emit_json(&serde_json::to_value(workspace.load_snapshot()?)?)
}

fn import_build(args: &[String]) -> CliResult {
    let flags = parse_flags(args, &["--out", "--file", "--name", "--profile"])?;
    let workspace = open_workspace(&flags)?;
    if let Some(file_path) = flags.get("--file") {
        let path = absolute(file_path);
        let bytes = std::fs::read(&path)?;
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("import.build");
        let (builds, build) = workspace.import_file_bytes(file_name, &bytes)?;
        return emit_json(&serde_json::json!({
            "build": build,
            "builds": builds,
            "selectedBuildId": workspace.load_progress()?.selected_build_id,
        }));
    }
    let mut raw = String::new();
    io::stdin().read_to_string(&mut raw)?;
    let build = workspace.import_inline(
        &raw,
        flags.get("--name").map(String::as_str),
        flags.get("--profile").map(String::as_str),
    )?;
    emit_json(&serde_json::json!({
        "build": build,
        "selectedBuildId": workspace.load_progress()?.selected_build_id,
    }))
}

fn parse_item(args: &[String]) -> CliResult {
    let flags = parse_flags(args, &["--out"])?;
    let workspace = open_workspace(&flags)?;
    let mut raw = String::new();
    io::stdin().read_to_string(&mut raw)?;
    match workspace.grade_item_text(&raw)? {
        Some(grade) => emit_json(&serde_json::to_value(grade)?),
        None => Err(CliError::Runtime(
            "stdin is not a gradeable Path of Exile 2 item".to_owned(),
        )),
    }
}

fn export_vetting(args: &[String]) -> CliResult {
    let flags = parse_flags(args, &["--out"])?;
    let workspace = open_workspace(&flags)?;
    let path = workspace.export_vetting_report()?;
    emit(&path.to_string_lossy())
}

fn filter_cmd(args: &[String]) -> CliResult {
    let mut write = false;
    let mut include_base = false;
    let mut value_args = Vec::new();
    for arg in args {
        match arg.as_str() {
            "--write" => write = true,
            "--include-base" => include_base = true,
            _ => value_args.push(arg.clone()),
        }
    }
    let flags = parse_flags(&value_args, &["--out"])?;
    let workspace = open_workspace(&flags)?;
    workspace.ingest_now()?;
    if write {
        let (path, report) = workspace.write_level_loot_filter(include_base)?;
        return emit_json(&serde_json::json!({
            "writtenPath": path.to_string_lossy(),
            "report": report,
        }));
    }
    emit_json(&serde_json::to_value(
        workspace.inspect_loot_filters(true)?,
    )?)
}
