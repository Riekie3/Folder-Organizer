//! Extra R1.11 tests for the rolling diagnostic log (no C# test class).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

const TS: &str = "2026-12-20 09:05:03.042";

fn service(dir: &tempfile::TempDir) -> (DiagnosticService, PathBuf) {
    let logs = dir.path().join("logs");
    let service = DiagnosticService::new(logs.clone(), || TS.to_owned());
    (service, logs)
}

fn read(path: &Path) -> String {
    String::from_utf8(fs::read(path).unwrap()).unwrap()
}

fn file_names(logs: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(logs)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn level_for_maps_setting_names_through_log_level_setting() {
    assert_eq!(DiagnosticLogLevel::Debug as i32, 0);
    assert_eq!(DiagnosticLogLevel::Info as i32, 1);
    assert_eq!(DiagnosticLogLevel::Warning as i32, 2);
    assert_eq!(DiagnosticLogLevel::Error as i32, 3);
    assert_eq!(DiagnosticLogLevel::Debug.tag(), "DBG");
    assert_eq!(DiagnosticLogLevel::Info.tag(), "INF");
    assert_eq!(DiagnosticLogLevel::Warning.tag(), "WRN");
    assert_eq!(DiagnosticLogLevel::Error.tag(), "ERR");
    assert_eq!(DiagnosticLogLevel::Warning.to_string(), "Warning");

    assert_eq!(DiagnosticService::level_for(None), DiagnosticLogLevel::Info);
    assert_eq!(
        DiagnosticService::level_for(Some("")),
        DiagnosticLogLevel::Info
    );
    assert_eq!(
        DiagnosticService::level_for(Some("Info")),
        DiagnosticLogLevel::Info
    );
    for name in ["Debug", "debug", " dbg ", "Verbose", "trace"] {
        assert_eq!(
            DiagnosticService::level_for(Some(name)),
            DiagnosticLogLevel::Debug,
            "{name}"
        );
    }
    for name in ["Warning", "warn", "WRN"] {
        assert_eq!(
            DiagnosticService::level_for(Some(name)),
            DiagnosticLogLevel::Warning,
            "{name}"
        );
    }
    for name in ["Error", "error", "errors", "err"] {
        assert_eq!(
            DiagnosticService::level_for(Some(name)),
            DiagnosticLogLevel::Error,
            "{name}"
        );
    }
    for name in ["whatever", "glass", "Information", "critical"] {
        assert_eq!(
            DiagnosticService::level_for(Some(name)),
            DiagnosticLogLevel::Info,
            "{name}"
        );
    }
}

#[test]
fn new_creates_the_directory_and_defaults_to_info_level() {
    let dir = tempfile::tempdir().unwrap();
    let logs = dir.path().join("nested").join("logs");
    let service = DiagnosticService::new(logs.clone(), || TS.to_owned());
    assert_eq!(service.log_directory(), logs.as_path());
    assert!(logs.is_dir());
    assert_eq!(service.current_log_level(), DiagnosticLogLevel::Info);

    service.set_current_log_level(DiagnosticLogLevel::Debug);
    assert_eq!(service.current_log_level(), DiagnosticLogLevel::Debug);
    service.set_current_log_level(DiagnosticLogLevel::Error);
    assert_eq!(service.current_log_level(), DiagnosticLogLevel::Error);

    assert_eq!(DiagnosticService::MAX_FILE_SIZE_BYTES, 1024 * 1024);
    assert_eq!(DiagnosticService::MAX_ROLLING_FILES, 5);
    assert!(!logs.join("glassfolders.log").exists());
}

#[test]
fn log_writes_csharp_lines_with_crlf_and_optional_error_text() {
    let dir = tempfile::tempdir().unwrap();
    let (service, logs) = service(&dir);
    service.log_info("GlassFolders started");
    service.log(
        DiagnosticLogLevel::Error,
        "Could not load the icon",
        Some("System.IO.FileNotFoundException: missing\r\n   at Load()"),
    );

    let bytes = fs::read(logs.join("glassfolders.log")).unwrap();
    assert_eq!(bytes[0], b'[', "no UTF-8 BOM, like File.AppendAllText");
    assert_eq!(
        String::from_utf8(bytes).unwrap(),
        format!(
            "[{TS}] [INF] GlassFolders started\r\n[{TS}] [ERR] Could not load the icon\r\nSystem.IO.FileNotFoundException: missing\r\n   at Load()\r\n"
        )
    );
}

#[test]
fn level_threshold_drops_lower_messages_before_reading_the_clock() {
    let dir = tempfile::tempdir().unwrap();
    let logs = dir.path().join("logs");
    let calls = Arc::new(AtomicUsize::new(0));
    let clock_calls = Arc::clone(&calls);
    let service = DiagnosticService::new(logs.clone(), move || {
        clock_calls.fetch_add(1, Ordering::SeqCst);
        "2026-12-20 10:00:00.000".to_owned()
    });

    service.log_debug("dropped");
    service.log_info("kept info");
    service.log_warn("kept warn", None);
    service.log_error("kept error", Some("cause"));
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    assert_eq!(
        read(&logs.join("glassfolders.log")),
        "[2026-12-20 10:00:00.000] [INF] kept info\r\n[2026-12-20 10:00:00.000] [WRN] kept warn\r\n[2026-12-20 10:00:00.000] [ERR] kept error\r\ncause\r\n"
    );

    service.set_current_log_level(DiagnosticLogLevel::Debug);
    service.log_debug("now kept");
    service.set_current_log_level(DiagnosticLogLevel::Error);
    service.log_info("dropped info");
    service.log_warn("dropped warn", Some("ignored cause"));
    service.log_error("only error", None);
    assert_eq!(calls.load(Ordering::SeqCst), 5);
    let text = read(&logs.join("glassfolders.log"));
    assert!(text.ends_with("[DBG] now kept\r\n[2026-12-20 10:00:00.000] [ERR] only error\r\n"));
    assert!(!text.contains("dropped"));
}

#[test]
fn unwritable_log_folder_is_silently_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let logs = dir.path().join("logs");
    fs::write(&logs, b"not a directory").unwrap();
    let service = DiagnosticService::new(logs.clone(), || TS.to_owned());
    service.log_info("nowhere to go");
    service.log_error("still nowhere", Some("cause"));
    assert_eq!(fs::read(&logs).unwrap(), b"not a directory");
}

#[test]
fn main_log_rolls_when_it_reaches_one_megabyte_and_not_before() {
    let dir = tempfile::tempdir().unwrap();
    let (service, logs) = service(&dir);
    let main = logs.join("glassfolders.log");
    let filler = vec![b'x'; (DiagnosticService::MAX_FILE_SIZE_BYTES - 1) as usize];
    fs::write(&main, &filler).unwrap();

    service.log_info("first");
    assert!(!logs.join("glassfolders.1.log").exists());
    let after_first = fs::read(&main).unwrap();
    let first_line = format!("[{TS}] [INF] first\r\n");
    assert_eq!(after_first.len(), filler.len() + first_line.len());
    assert!(after_first.starts_with(&filler));

    // The file is now above 1 MB, so the next write rolls first and leaves a
    // fresh main file holding only the new line.
    service.log_info("second");
    assert_eq!(
        fs::read(logs.join("glassfolders.1.log")).unwrap(),
        after_first
    );
    assert_eq!(read(&main), format!("[{TS}] [INF] second\r\n"));

    // Exactly 1 MB already rolls too (`if (info.Length < MaxFileSizeBytes) return;`).
    let exact = vec![b'y'; DiagnosticService::MAX_FILE_SIZE_BYTES as usize];
    fs::write(&main, &exact).unwrap();
    service.log_info("third");
    assert_eq!(read(&main), format!("[{TS}] [INF] third\r\n"));
    assert_eq!(fs::read(logs.join("glassfolders.1.log")).unwrap(), exact);
}

#[test]
fn roll_shifts_older_files_and_removes_the_oldest() {
    let dir = tempfile::tempdir().unwrap();
    let (service, logs) = service(&dir);
    let main = logs.join("glassfolders.log");
    let big = vec![b'm'; DiagnosticService::MAX_FILE_SIZE_BYTES as usize];
    fs::write(&main, &big).unwrap();
    fs::write(logs.join("glassfolders.1.log"), b"one").unwrap();
    fs::write(logs.join("glassfolders.2.log"), b"two").unwrap();
    // .3 is missing on purpose: present files still shift around the gap.
    fs::write(logs.join("glassfolders.4.log"), b"four").unwrap();

    service.log_info("newest");

    assert_eq!(read(&main), format!("[{TS}] [INF] newest\r\n"));
    assert_eq!(fs::read(logs.join("glassfolders.1.log")).unwrap(), big);
    assert_eq!(fs::read(logs.join("glassfolders.2.log")).unwrap(), b"one");
    assert_eq!(fs::read(logs.join("glassfolders.3.log")).unwrap(), b"two");
    assert!(!logs.join("glassfolders.4.log").exists());
    assert!(!logs.join("glassfolders.5.log").exists());
    assert_eq!(
        file_names(&logs),
        [
            "glassfolders.1.log",
            "glassfolders.2.log",
            "glassfolders.3.log",
            "glassfolders.log"
        ]
    );
}

#[test]
fn repeated_rolls_keep_only_five_log_files() {
    let dir = tempfile::tempdir().unwrap();
    let (service, logs) = service(&dir);
    let main = logs.join("glassfolders.log");
    for index in 0..8u8 {
        let fill = b'a' + index;
        fs::write(
            &main,
            vec![fill; DiagnosticService::MAX_FILE_SIZE_BYTES as usize],
        )
        .unwrap();
        service.log_info(&format!("line {index}"));
    }

    assert_eq!(
        file_names(&logs),
        [
            "glassfolders.1.log",
            "glassfolders.2.log",
            "glassfolders.3.log",
            "glassfolders.4.log",
            "glassfolders.log"
        ]
    );
    // The four newest fills survived in .1 (newest) through .4 (oldest kept).
    for (name, fill) in [
        ("glassfolders.1.log", b'h'),
        ("glassfolders.2.log", b'g'),
        ("glassfolders.3.log", b'f'),
        ("glassfolders.4.log", b'e'),
    ] {
        let bytes = fs::read(logs.join(name)).unwrap();
        assert_eq!(bytes.len(), DiagnosticService::MAX_FILE_SIZE_BYTES as usize);
        assert!(bytes.iter().all(|&byte| byte == fill), "{name}");
    }
    assert_eq!(read(&main), format!("[{TS}] [INF] line 7\r\n"));
}
