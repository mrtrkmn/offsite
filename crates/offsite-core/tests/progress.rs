//! Live progress: smoothing, the time left, rclone's statistics, and the
//! progress file a run keeps while it lasts.
#![cfg_attr(not(feature = "rclone"), allow(unused_imports, dead_code))]
mod common;

use std::fs;

use common::{tree, FakeRunner, MemorySecrets, Tmp};
use offsite_core::config::Config;
#[cfg(feature = "rclone")]
use offsite_core::mirror::{self, Rclone};
use offsite_core::progress::{self, Live, Meter, Reporter};
use offsite_core::store::Rustic;
use offsite_core::sync::{Engine, Target};
use offsite_core::{items, Home};

// --- rates and time left ---------------------------------------------------------

#[test]
fn rates_settle_on_a_steady_transfer_and_ignore_a_single_burst() {
    let mut meter = Meter::default();
    // 1 MB/s and 3 files/s for a minute.
    for second in 0..=60u64 {
        meter.sample(second as f64, second * 1_000_000, second * 3);
    }
    let bps = meter.bytes_per_second().unwrap();
    assert!((bps - 1_000_000.0).abs() < 1.0, "{bps}");
    assert!((meter.files_per_minute().unwrap() - 180.0).abs() < 0.01);
    // One second at ten times the speed moves the smoothed rate only a little.
    meter.sample(61.0, 70_000_000, 186);
    let after = meter.bytes_per_second().unwrap();
    assert!(after < 1_400_000.0, "{after}");
}

#[test]
fn time_left_waits_until_stable_then_takes_the_slower_estimate() {
    let mut meter = Meter::default();
    for second in 0..=20u64 {
        meter.sample(second as f64, second * 1_000_000, second * 3);
    }
    assert_eq!(meter.eta(10_000_000, 30), None, "estimating before 30 s");
    for second in 21..=40u64 {
        meter.sample(second as f64, second * 1_000_000, second * 3);
    }
    // 100 MB at 1 MB/s is 100 s; 30,000 small files at 3 files/s is 10,000 s.
    assert_eq!(meter.eta(100_000_000, 30_000), Some((10_000, "files")));
    // Few big files: bandwidth decides.
    assert_eq!(meter.eta(100_000_000, 3), Some((100, "bytes")));
    // Samples closer than half a second are not used.
    let before = meter.bytes_per_second();
    meter.sample(40.1, 999_000_000, 120);
    assert_eq!(meter.bytes_per_second(), before);
}

#[test]
fn an_estimate_beyond_a_week_is_not_given() {
    let mut meter = Meter::default();
    for second in 0..=40u64 {
        meter.sample(second as f64, second * 10, second / 10);
    }
    assert_eq!(meter.eta(100_000_000_000, 150_000), None, "219 days is not an answer");
}

#[test]
fn nothing_moving_gives_no_estimate() {
    let mut meter = Meter::default();
    for second in 0..=40u64 {
        meter.sample(second as f64, 0, 0);
    }
    assert_eq!(meter.eta(5, 5), None);
    assert_eq!(meter.eta(0, 0), Some((0, "bytes")));
}

#[test]
fn words_for_counts_and_durations() {
    assert_eq!(progress::count(177_676), "177,676");
    assert_eq!(progress::count(999), "999");
    assert_eq!(progress::count(1_000_000), "1,000,000");
    assert_eq!(progress::duration(12), "less than a minute");
    assert_eq!(progress::duration(70), "about 1 minute");
    assert_eq!(progress::duration(25 * 60), "about 25 minutes");
    assert_eq!(progress::duration(11 * 3600 + 600), "about 11 hours");
    assert_eq!(progress::duration(3 * 86400), "about 3 days");
}

// --- rclone's statistics -------------------------------------------------------------

const STATS: &str = r#"{"time":"2026-12-03T23:47:18.485289+01:00","level":"info","msg":"\nTransferred:   \t  585.938 KiB / 585.938 KiB, 100%, 0 B/s, ETA -\nChecks:                 2 / 2, 100%, Listed 6\n","stats":{"bytes":600000,"checks":2,"errors":1,"totalBytes":600000,"totalChecks":2,"totalTransfers":2,"transfers":2,"transferring":[{"name":"photos/big.jpg","size":5000000,"bytes":100}]},"source":"accounting/stats.go:554"}"#;

#[cfg(feature = "rclone")]
#[test]
fn statistics_are_read_from_rclones_json_log() {
    let live = mirror::parse_stats(STATS).unwrap();
    assert_eq!(live, Live { checks: 2, transfers: 2, bytes: 600_000, errors: 1, transferring: vec!["photos/big.jpg".into()] });
    assert_eq!(mirror::parse_stats(r#"{"level":"info","msg":"Copied (new)","object":"a"}"#), None);
    assert_eq!(mirror::parse_stats("not json"), None);
}

#[cfg(feature = "rclone")]
#[test]
fn the_log_file_gets_readable_lines() {
    let line = r#"{"time":"2026-12-03T23:47:18.485021+01:00","level":"info","msg":"Copied (new)","size":300000,"object":"f3"}"#;
    assert_eq!(mirror::log_text(line), "2026-12-03 23:47:18 INFO  : f3: Copied (new)");
    let stats = mirror::log_text(STATS);
    assert!(stats.starts_with("2026-12-03 23:47:18 INFO  : Transferred:") && stats.contains("ETA -; Checks:"), "{stats}");
    assert_eq!(mirror::log_text("plain words"), "plain words");
}

// --- the progress file -------------------------------------------------------------

fn written(home: &Home) -> progress::Progress {
    serde_json::from_str(&fs::read_to_string(home.progress_path()).unwrap()).unwrap()
}

#[test]
fn a_resumed_run_starts_partway_and_counts_skipped_files_as_done() {
    let t = Tmp::new();
    let reporter = Reporter::start(&t.home);
    reporter.item(1, 3, "Documents");
    let p = written(&t.home);
    assert_eq!((p.phase.as_str(), p.item_index, p.item_count, p.pid), ("scanning", 1, 3, std::process::id()));
    // 1,000 files of 10 MB in all; 400 files (4 MB) still to upload by Offsite's record.
    reporter.planned(1_000, 10_000_000, 400, 4_000_000);
    let p = written(&t.home);
    assert_eq!((p.phase.as_str(), p.files_done, p.files_total, p.bytes_done, p.bytes_total), ("checking", 600, 1_000, 6_000_000, 10_000_000));
    // rclone finds 100 of them already on Drive, uploads 50.
    reporter.rclone_at(1.0, &Live { checks: 100, transfers: 50, bytes: 500_000, errors: 0, transferring: vec!["a/b.txt".into()] });
    reporter.rclone_at(7.0, &Live { checks: 100, transfers: 60, bytes: 600_000, errors: 0, transferring: vec!["a/b.txt".into()] });
    let p = reporter.snapshot();
    assert_eq!((p.phase.as_str(), p.files_done, p.bytes_done), ("uploading", 760, 7_600_000));
    assert_eq!(p.current_file.as_deref(), Some("a/b.txt"));
    assert_eq!(p.eta_seconds, None, "not stable yet");
    reporter.finishing();
    assert_eq!(reporter.snapshot().files_done, 1_000);
    reporter.drive("Personal");
    let p = written(&t.home);
    assert_eq!((p.phase.as_str(), p.drive.as_deref(), p.files_total, p.bytes_total), ("storing_on_drive", Some("Personal"), 0, 0));
    reporter.drive_bytes(5, 10);
    assert_eq!((reporter.snapshot().bytes_done, reporter.snapshot().bytes_total), (5, 10));
    assert_eq!(progress::read(&t.home).unwrap().run_id, p.run_id, "a live run is read back");
    drop(reporter);
    assert!(!t.home.progress_path().exists(), "removed when the run ends");
    assert_eq!(progress::read(&t.home), None);
}

#[test]
fn a_file_left_by_a_process_that_is_gone_is_ignored() {
    let t = Tmp::new();
    fs::create_dir_all(t.home.dir()).unwrap();
    let mut child = std::process::Command::new("/usr/bin/true").spawn().unwrap();
    let gone = child.id();
    child.wait().unwrap();
    let stale = progress::Progress { pid: gone, item: "Docs".into(), phase: "uploading".into(), ..Default::default() };
    fs::write(t.home.progress_path(), serde_json::to_string(&stale).unwrap()).unwrap();
    assert_eq!(progress::read(&t.home), None);
    fs::write(t.home.progress_path(), "{ broken").unwrap();
    assert_eq!(progress::read(&t.home), None);
}

#[cfg(feature = "rclone")]
#[test]
fn a_sync_reports_real_totals_while_rclone_runs() {
    let t = Tmp::new();
    let config = Config { remote: "g:macOS".into(), ..Config::defaults(&t.home) };
    let run = FakeRunner::default();
    run.on(&["rclone", "lsf"], 3, "");
    run.on(&["rclone", "about"], 0, "{}");
    let root = tree(&t.path.join("Docs"), &[("a.txt", "12345"), ("b.txt", "123"), ("c.txt", "1")]);
    let item = items::add(&t.home, &root, None, false).unwrap();
    // a.txt was uploaded by an earlier run.
    let scan = items::scan(&t.home, &item).unwrap();
    let mut done = offsite_core::ignore::Files::new();
    done.insert("a.txt".into(), scan.files["a.txt"]);
    items::save_manifest(&t.home, "Docs", &done).unwrap();

    let home = t.home.clone();
    let seen = std::rc::Rc::new(std::cell::RefCell::new(None));
    let keep = seen.clone();
    let stats = STATS.replace(r#""errors":1"#, r#""errors":2"#);
    run.on_stderr_effect(&["rclone", "copy"], &format!("{STATS}\n{stats}\n"), move |cmd| {
        assert!(cmd.args.windows(2).any(|w| w == ["--stats", "1s"]) && cmd.args.contains(&"--use-json-log".to_string()), "{:?}", cmd.args);
        *keep.borrow_mut() = Some(written(&home));
    });
    let secrets = MemorySecrets::default();
    let reporter = std::sync::Arc::new(Reporter::start(&t.home));
    let engine = Engine {
        home: &t.home,
        config: &config,
        mirror: Box::new(Rclone::new(&run, 8)),
        store: &Rustic,
        secrets: &secrets,
        progress: Some(reporter.clone()),
    };
    engine.sync_all(None, false, Target::All).unwrap();
    let during = seen.borrow().clone().expect("copy ran");
    assert_eq!((during.item.as_str(), during.item_index, during.item_count), ("Docs", 1, 1));
    assert_eq!((during.files_done, during.files_total, during.bytes_done, during.bytes_total), (1, 3, 5, 9));
    assert_eq!(reporter.snapshot().last_error_count, 2, "rclone's statistics reached the progress");
    drop(engine);
    drop(reporter);
    assert!(!t.home.progress_path().exists());
}

// --- a resumed upload, as seen on a real run (2026-12-04) ------------------------

/// Statistics sampled 45 s apart while rclone was confirming the ~30,000 files
/// already on Drive: files_done went 4302, 7653, 11511, 14639, 17796, with only
/// a trickle of transfers. That run reported "uploading", 563 B/s and 219 days.
const CONFIRMING: [(u64, u64, u64); 5] = [
    // (checks, transfers, bytes)
    (4_280, 22, 260_000),
    (7_620, 33, 520_000),
    (11_470, 41, 580_000),
    (14_590, 49, 593_000),
    (17_740, 56, 606_000),
];

fn resumed() -> (Tmp, Reporter) {
    let t = Tmp::new();
    let reporter = Reporter::start(&t.home);
    reporter.item(1, 1, "Documents");
    // Offsite's record has nothing (the first run was interrupted): all 177,719 to go.
    reporter.planned(177_719, 11_800_000_000, 177_719, 11_800_000_000);
    (t, reporter)
}

fn live(checks: u64, transfers: u64, bytes: u64) -> Live {
    Live { checks, transfers, bytes, errors: 0, transferring: vec!["Projects/x.json".into()] }
}

#[test]
fn confirming_files_in_place_is_checking_with_no_rate_or_time_left() {
    let (_t, reporter) = resumed();
    for (i, (checks, transfers, bytes)) in CONFIRMING.iter().enumerate() {
        reporter.rclone_at(45.0 * (i + 1) as f64, &live(*checks, *transfers, *bytes));
        let p = reporter.snapshot();
        assert_eq!(p.phase, "checking", "sample {i}");
        assert_eq!(p.files_done, checks + transfers);
        assert_eq!((p.bytes_per_second, p.files_per_minute, p.eta_seconds), (None, None, None), "sample {i}");
        assert_eq!(p.current_file, None);
    }
    assert_eq!(reporter.snapshot().files_done, 17_796);
}

#[test]
fn rates_start_fresh_when_transfers_begin_and_ignore_the_checking_before() {
    let (_t, reporter) = resumed();
    for (i, (checks, transfers, bytes)) in CONFIRMING.iter().enumerate() {
        reporter.rclone_at(45.0 * (i + 1) as f64, &live(*checks, *transfers, *bytes));
    }
    // Then steady uploading at 1 MB/s and 3 files/s, with checkers still
    // running ahead at 2 files/s.
    let (c0, f0, b0) = (17_740u64, 56u64, 606_000u64);
    let start = 225.0;
    for second in 1..=60u64 {
        reporter.rclone_at(start + second as f64, &live(c0 + 2 * second, f0 + 3 * second, b0 + 1_000_000 * second));
        let p = reporter.snapshot();
        if second == 3 {
            assert_eq!(p.phase, "checking", "a few seconds of transfers are not yet a change");
        }
        if second == 10 {
            assert_eq!(p.phase, "uploading");
            assert_eq!(p.eta_seconds, None, "estimating until 30 s of transfers");
        }
    }
    let p = reporter.snapshot();
    assert_eq!(p.phase, "uploading");
    let bps = p.bytes_per_second.unwrap();
    assert!((bps - 1_000_000.0).abs() < 1_000.0, "not dragged down by the checking: {bps}");
    assert!((p.files_per_minute.unwrap() - 180.0).abs() < 0.5);
    // Left: 177,719 - (17,860 + 236) files at 3/s; files limit.
    let files_left = 177_719 - p.files_done;
    let eta = p.eta_seconds.expect("stable after 30 s of transfers");
    assert!((eta as f64 - files_left as f64 / 3.0).abs() < 60.0, "{eta} vs {files_left}");
    assert_eq!(p.eta_limited_by.as_deref(), Some("files"));
    assert!(eta < progress::LONGEST_ETA_SECONDS);
}

#[test]
fn a_long_pause_for_checks_mid_upload_does_not_slow_the_rate() {
    let (_t, reporter) = resumed();
    let mut t = 0.0;
    let (mut checks, mut files, mut bytes) = (0u64, 0u64, 0u64);
    let mut step = |reporter: &Reporter, dc: u64, df: u64, db: u64| {
        t += 1.0;
        checks += dc;
        files += df;
        bytes += db;
        reporter.rclone_at(t, &live(checks, files, bytes));
    };
    for _ in 0..60 {
        step(&reporter, 0, 3, 1_000_000);
    }
    assert_eq!(reporter.snapshot().phase, "uploading");
    for _ in 0..120 {
        step(&reporter, 75, 0, 0);
    }
    let p = reporter.snapshot();
    assert_eq!(p.phase, "checking");
    assert_eq!(p.eta_seconds, None);
    for _ in 0..10 {
        step(&reporter, 0, 3, 1_000_000);
    }
    let p = reporter.snapshot();
    assert_eq!(p.phase, "uploading");
    let bps = p.bytes_per_second.unwrap();
    assert!(bps > 900_000.0, "two minutes of checking left out: {bps}");
    assert!(p.eta_seconds.is_some(), "measured long enough before the pause");
}
