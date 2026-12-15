//! `@input` and `@source` through the source manager, without network: the setup panel lists
//! what is missing, a new host waits for the user's approval, a refused host fails, and a CSV
//! file the user chose fills the state and the computes that read it.

use serde_json::{Map, json};
use sliver_ai_bridge::sources::read_source;
use sliver_host_core::SetupFieldKind;
use sliver_os_shell::SliverRuntime;
use sliver_os_shell::sources::SourceManager;
use std::time::Instant;

const WEATHER: &str = r#"@meta { title: "Weather" }
@input lat = { label: "Latitude", placeholder: "48.85" }
@input api_key = { label: "API key", secret: true, host: "api.example.com" }
@source forecast = { url: "https://api.example.com/v1?lat={$lat}", headers: { "X-Key": "{secret:api_key}" }, pick: "hourly" }
root = Stack(children: [Badge(label: $forecast_status), Text(text: $forecast_error)])
"#;

const BANK: &str = r#"@meta { title: "Bank" }
@source tx = { file: "csv", label: "Bank export (CSV)" }
@compute total = ($tx || []).reduce((a, t) => a + t.amount, 0)
root = Stat(label: "Balance", value: $total)
"#;

fn field_keys(rt: &SliverRuntime) -> Vec<(String, SetupFieldKind)> {
    rt.host
        .chrome
        .setup
        .fields
        .iter()
        .map(|f| (f.key.clone(), f.kind))
        .collect()
}

#[test]
fn missing_values_secrets_and_host_approval() {
    let mut rt = SliverRuntime::boot_in_memory().expect("boot");
    rt.load_openui_document(WEATHER);
    let mut m = SourceManager::default();

    let (starts, _) = m.tick(&mut rt, Instant::now());
    assert!(starts.is_empty());
    // Everything missing is asked at once: the value and the key.
    assert_eq!(
        field_keys(&rt),
        vec![
            ("lat".to_string(), SetupFieldKind::Text),
            ("api_key".to_string(), SetupFieldKind::Secret)
        ]
    );
    assert_eq!(rt.host.state.get("forecast_status"), Some(&json!("waiting")));

    let mut v = Map::new();
    v.insert("lat".into(), json!("48.85"));
    rt.set_host_values(v);
    m.tick(&mut rt, Instant::now());
    assert_eq!(field_keys(&rt), vec![("api_key".to_string(), SetupFieldKind::Secret)]);
    assert!(rt.host.chrome.setup.fields[0].note.contains("api.example.com"));

    rt.host.source_secrets.set("api_key", "api.example.com", "k-123456".into());
    let (starts, _) = m.tick(&mut rt, Instant::now());
    assert!(starts.is_empty(), "a new host waits for approval");
    let modal = rt.host.chrome.pending_modal.clone().expect("approval modal");
    assert_eq!(modal.resource, "https://api.example.com/");
    assert!(!modal.parameters_pretty.contains("k-123456"), "the modal never shows a secret");

    rt.host
        .broker
        .resolve_user_gate(modal.request_id, false, &mut rt.host.chrome);
    assert!(m.on_gate_decision(modal.request_id, false));
    m.tick(&mut rt, Instant::now());
    assert_eq!(rt.host.state.get("forecast_status"), Some(&json!("error")));
    assert_eq!(rt.host.chrome.setup.errors.len(), 1);
    // The secret never reaches the state.
    assert!(!serde_json::to_string(rt.host.state.as_map()).unwrap().contains("k-123456"));
}

#[tokio::test]
async fn csv_file_source_fills_state_and_computes() {
    let dir = std::env::temp_dir().join(format!("sliver-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let csv = dir.join("bank.csv");
    std::fs::write(&csv, "date,label,amount\n2026-12-01,Rent,-1200\n2026-12-05,Salary,4100\n").unwrap();

    let mut rt = SliverRuntime::boot_in_memory().expect("boot");
    rt.load_openui_document(BANK);
    let mut m = SourceManager::default();
    m.tick(&mut rt, Instant::now());
    assert_eq!(field_keys(&rt), vec![("tx".to_string(), SetupFieldKind::File)]);

    m.set_file("tx", csv);
    let (starts, _) = m.tick(&mut rt, Instant::now());
    assert_eq!(starts.len(), 1, "a chosen file needs no host approval");
    for (name, fp, read) in starts {
        let result = read_source(read).await;
        m.on_result(&mut rt, &name, &fp, result);
    }
    assert_eq!(rt.host.state.get("tx_status"), Some(&json!("ok")));
    assert_eq!(rt.host.state.get("total").and_then(|v| v.as_f64()), Some(2900.0));
    m.tick(&mut rt, Instant::now());
    assert!(rt.host.chrome.setup.fields.is_empty(), "nothing is missing any more");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_refused_host_gets_allow_and_asks_again() {
    let mut rt = SliverRuntime::boot_in_memory().expect("boot");
    rt.load_openui_document(WEATHER);
    let mut v = Map::new();
    v.insert("lat".into(), json!("48.85"));
    rt.set_host_values(v);
    rt.host.source_secrets.set("api_key", "api.example.com", "k-123456".into());
    let mut m = SourceManager::default();
    m.tick(&mut rt, Instant::now());
    let modal = rt.host.chrome.pending_modal.clone().expect("approval modal");
    rt.host.broker.resolve_user_gate(modal.request_id, false, &mut rt.host.chrome);
    m.on_gate_decision(modal.request_id, false);
    m.tick(&mut rt, Instant::now());
    let row = rt.host.chrome.setup.errors[0].clone();
    assert_eq!(row.kind, sliver_host_core::SetupErrorKind::Refused);
    assert_eq!(row.button_label(), "Allow…");

    m.allow_again("forecast");
    m.tick(&mut rt, Instant::now());
    assert!(rt.host.chrome.pending_modal.is_some(), "Allow brings the approval modal back");
}

#[test]
fn a_source_defined_wrong_is_a_problem_and_its_row_offers_a_fix() {
    const BAD: &str = r#"@meta { title: "Machine" }
@source temp = { system: "thermal", every: 5 }
@source procs = { system: "processes", every: 3 }
@action reload() = mcp://system/processes({})
root = Stack(children: [Text($temp_status), Button("Read now", @reload)])
"#;
    let mut rt = SliverRuntime::boot_in_memory().expect("boot");
    rt.load_openui_document(BAD);
    let problems = rt.workspace_problems();
    assert!(problems.iter().any(|p| p.starts_with("`@source temp` cannot be read") && p.contains("\"processes\"")), "{problems:?}");
    assert!(!problems.iter().any(|p| p.contains("`@source procs`")), "processes is a reading: {problems:?}");
    assert!(problems.iter().any(|p| p.contains("`mcp://system/processes`")), "{problems:?}");

    let mut m = SourceManager::default();
    let (starts, _) = m.tick(&mut rt, Instant::now());
    assert_eq!(starts.len(), 1, "procs is read");
    let row = &rt.host.chrome.setup.errors[0];
    assert_eq!((row.name.as_str(), row.kind), ("temp", sliver_host_core::SetupErrorKind::Definition));
    assert_eq!(row.button_label(), "Fix with AI");

    m.start_fix("temp");
    m.tick(&mut rt, Instant::now());
    assert!(rt.host.chrome.setup.errors[0].busy, "the row says the fix runs");
    m.end_fixes();
    m.tick(&mut rt, Instant::now());
    assert!(!rt.host.chrome.setup.errors[0].busy);
}

#[tokio::test]
async fn retry_keeps_its_row_busy_then_says_it_failed_again() {
    let mut rt = SliverRuntime::boot_in_memory().expect("boot");
    rt.load_openui_document(BANK);
    let mut m = SourceManager::default();
    let missing = std::env::temp_dir().join("sliver-no-such-file-for-retry.csv");
    m.set_file("tx", missing);

    let read_once = |m: &mut SourceManager, rt: &mut SliverRuntime| {
        let (starts, _) = m.tick(rt, Instant::now());
        assert_eq!(starts.len(), 1);
        starts.into_iter().next().unwrap()
    };
    let (name, fp, read) = read_once(&mut m, &mut rt);
    let result = read_source(read).await;
    assert!(result.is_err());
    m.on_result(&mut rt, &name, &fp, result);
    m.tick(&mut rt, Instant::now());
    let row = rt.host.chrome.setup.errors[0].clone();
    assert_eq!((row.kind, row.busy, row.button_label()), (sliver_host_core::SetupErrorKind::Read, false, "Retry"));

    m.retry(&rt, "tx");
    let (name, fp, read) = read_once(&mut m, &mut rt);
    let row = rt.host.chrome.setup.errors[0].clone();
    assert!(row.busy && row.note == "Reading again…", "{row:?}");
    assert!(row.message.contains("cannot read"), "the last error stays on the row while it reads: {row:?}");
    assert_eq!(row.button_label(), "Reading…");

    m.on_result(&mut rt, &name, &fp, read_source(read).await);
    m.tick(&mut rt, Instant::now());
    let row = rt.host.chrome.setup.errors[0].clone();
    assert!(!row.busy && row.note.starts_with("Failed again at "), "{row:?}");
}
