//! Benchmark harness for large-file behaviour.
//!
//! `ferrite-cli bench` measures the paths that matter most for an editor that
//! claims to handle large files well: opening (mapping + line index), a full
//! streaming scan (`stats`), reading the first viewport, random line/column
//! lookups, and a whole-document literal search.

use std::fs::{self, File};
use std::io::{BufWriter, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use ferrite_core::{find_all, Document, SearchOptions};
use serde::Serialize;

use crate::args::BenchArgs;
use crate::error::{CliError, EXIT_OK};

/// Literal query used for the search benchmark.
const SEARCH_QUERY: &str = "needle";
/// Every n-th generated line contains [`SEARCH_QUERY`].
const NEEDLE_EVERY: usize = 97;
/// Lines read to simulate the first viewport.
const VIEWPORT_LINES: usize = 50;
/// Line/column lookups performed by the random-access benchmark.
const RANDOM_LOOKUPS: usize = 1000;
/// Buffer size used while generating the synthetic sample.
const SAMPLE_BUFFER_BYTES: usize = 256 * 1024;

#[derive(Debug, Serialize)]
struct BenchReport {
    file: String,
    generated: bool,
    bytes: u64,
    lines: usize,
    encoding: &'static str,
    line_ending: &'static str,
    memory_mapped: bool,
    pieces: usize,
    open_ms: f64,
    stats_ms: f64,
    stats_mib_per_s: f64,
    stats_chars: usize,
    stats_words: usize,
    viewport_ms: f64,
    viewport_lines: usize,
    random_access_ms: f64,
    random_access_lookups: usize,
    search_ms: f64,
    search_mib_per_s: f64,
    search_query: &'static str,
    search_matches: usize,
    total_ms: f64,
}

/// Temporary synthetic input file removed when dropped.
struct Sample {
    path: PathBuf,
    bytes: u64,
    lines: usize,
}

impl Drop for Sample {
    fn drop(&mut self) {
        match fs::remove_file(&self.path) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(_) => {
                // Best-effort cleanup; benchmark output is already complete.
            }
        }
    }
}

fn sample_path() -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    std::env::temp_dir().join(format!("ferrite-bench-{}-{stamp}.txt", std::process::id()))
}

/// Writes deterministic pseudo-random source-like lines until `target_bytes`
/// have been produced.
fn write_sample(path: &Path, target_bytes: u64) -> Result<(u64, usize), CliError> {
    let file = File::create(path)?;
    let mut writer = BufWriter::with_capacity(SAMPLE_BUFFER_BYTES, file);
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut bytes = 0u64;
    let mut lines = 0usize;
    while bytes < target_bytes {
        lines += 1;
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let a = (state >> 33) % 100_000;
        let b = (state >> 17) % 97;
        let line = if lines % NEEDLE_EVERY == 0 {
            format!("// needle checkpoint {lines} {a} {b}\n")
        } else {
            match lines % 4 {
                0 => format!(
                    "fn handler_{a}(input: &str) -> usize {{ let value = input.len() + {b}; value }}\n"
                ),
                1 => format!("    let record_{a} = compute({b}, \"ferrite sample line\");\n"),
                2 => format!("// generated benchmark line {a} seed {b}\n"),
                _ => format!("struct Item{a} {{ count: usize, label: &'static str }}\n"),
            }
        };
        writer.write_all(line.as_bytes())?;
        bytes += line.len() as u64;
    }
    writer.flush()?;
    Ok((bytes, lines))
}

fn create_sample(size_mib: usize) -> Result<Sample, CliError> {
    let path = sample_path();
    let mut sample = Sample {
        path,
        bytes: 0,
        lines: 0,
    };
    let target = (size_mib as u64).saturating_mul(1024 * 1024);
    let (bytes, lines) = write_sample(&sample.path, target)?;
    sample.bytes = bytes;
    sample.lines = lines;
    Ok(sample)
}

fn elapsed_ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

fn throughput_mib_per_s(bytes: u64, elapsed_ms: f64) -> f64 {
    if elapsed_ms <= 0.0 {
        return 0.0;
    }
    let mib = bytes as f64 / (1024.0 * 1024.0);
    mib / (elapsed_ms / 1000.0)
}

/// Runs the `bench` subcommand.
pub(crate) fn cmd_bench<W: Write>(args: &BenchArgs, out: &mut W) -> Result<u8, CliError> {
    let total_start = Instant::now();
    let (sample, path, generated) = match &args.file {
        Some(file) => (None, file.clone(), false),
        None => {
            let created = create_sample(args.size_mib)?;
            let path = created.path.clone();
            (Some(created), path, true)
        }
    };

    let open_start = Instant::now();
    let document = Document::open(&path)?;
    let open_ms = elapsed_ms(open_start);

    let file_bytes = match &sample {
        Some(created) => created.bytes,
        None => fs::metadata(&path)?.len(),
    };

    let stats_start = Instant::now();
    let stats = document.stats();
    let stats_ms = elapsed_ms(stats_start);

    let viewport_start = Instant::now();
    let viewport_lines = document.line_count().min(VIEWPORT_LINES);
    let mut viewport_checksum = 0usize;
    for line in 0..viewport_lines {
        viewport_checksum = viewport_checksum.wrapping_add(document.read_line_text(line)?.len());
    }
    std::hint::black_box(viewport_checksum);
    let viewport_ms = elapsed_ms(viewport_start);

    let random_start = Instant::now();
    let mut random_checksum = 0usize;
    let step = document.len() / RANDOM_LOOKUPS;
    for index in 0..RANDOM_LOOKUPS {
        let offset = step.saturating_mul(index).min(document.len());
        let (line, column) = document.line_col(offset)?;
        let text = document.read_line_text(line)?;
        random_checksum = random_checksum.wrapping_add(text.len() ^ column);
    }
    std::hint::black_box(random_checksum);
    let random_access_ms = elapsed_ms(random_start);

    let search_start = Instant::now();
    let matches = find_all(&document, SEARCH_QUERY, &SearchOptions::default())?;
    let search_ms = elapsed_ms(search_start);
    let search_matches = matches.len();

    let report = BenchReport {
        file: if generated {
            "<generated>".to_owned()
        } else {
            path.display().to_string()
        },
        generated,
        bytes: file_bytes,
        lines: document.line_count(),
        encoding: document.encoding().label(),
        line_ending: document.line_ending().label(),
        memory_mapped: document.is_pristine_mapped(),
        pieces: document.piece_count(),
        open_ms,
        stats_ms,
        stats_mib_per_s: throughput_mib_per_s(file_bytes, stats_ms),
        stats_chars: stats.chars,
        stats_words: stats.words,
        viewport_ms,
        viewport_lines,
        random_access_ms,
        random_access_lookups: RANDOM_LOOKUPS,
        search_ms,
        search_mib_per_s: throughput_mib_per_s(file_bytes, search_ms),
        search_query: SEARCH_QUERY,
        search_matches,
        total_ms: elapsed_ms(total_start),
    };
    drop(sample);

    if args.json {
        let rendered = serde_json::to_string_pretty(&report)?;
        writeln!(out, "{rendered}")?;
    } else {
        writeln!(out, "Ferrite benchmark")?;
        writeln!(
            out,
            "  file:              {} ({:.1} MiB)",
            report.file,
            report.bytes as f64 / (1024.0 * 1024.0)
        )?;
        writeln!(
            out,
            "  size:              {} bytes, {} lines, {} chars",
            report.bytes, report.lines, report.stats_chars
        )?;
        writeln!(
            out,
            "  encoding:          {} / {} line endings, memory mapped: {}, pieces: {}",
            report.encoding,
            report.line_ending,
            if report.memory_mapped { "yes" } else { "no" },
            report.pieces
        )?;
        writeln!(out)?;
        writeln!(out, "  open:              {:9.3} ms", report.open_ms)?;
        writeln!(
            out,
            "  stats:             {:9.3} ms  ({:.1} MiB/s)",
            report.stats_ms, report.stats_mib_per_s
        )?;
        writeln!(
            out,
            "  viewport ({}):     {:9.3} ms",
            report.viewport_lines, report.viewport_ms
        )?;
        writeln!(
            out,
            "  random access ({}): {:7.3} ms",
            report.random_access_lookups, report.random_access_ms
        )?;
        writeln!(
            out,
            "  search:            {:9.3} ms  ({:.1} MiB/s, {} matches for {:?})",
            report.search_ms, report.search_mib_per_s, report.search_matches, report.search_query
        )?;
        writeln!(out, "  total:             {:9.3} ms", report.total_ms)?;
    }
    Ok(EXIT_OK)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::parse;
    use crate::error::CliError;
    use std::ffi::OsString;

    #[test]
    fn generated_sample_matches_requested_size_and_is_cleaned_up() {
        let sample = create_sample(1).expect("sample");
        let on_disk = fs::metadata(&sample.path).expect("metadata").len();
        assert_eq!(on_disk, sample.bytes);
        assert!(sample.bytes >= 1024 * 1024);
        assert!(sample.bytes < 1024 * 1024 + 256);
        assert!(sample.lines > 10_000);
        let path = sample.path.clone();
        drop(sample);
        assert!(fs::metadata(path).is_err());
    }

    #[test]
    fn bench_json_reports_all_metrics() {
        let args = [
            OsString::from("bench"),
            OsString::from("--size-mib"),
            OsString::from("1"),
            OsString::from("--json"),
        ];
        let invocation = parse(&args).expect("parse");
        let crate::args::Invocation::Command(command) = invocation else {
            panic!("expected bench command");
        };
        let mut out = Vec::new();
        let code = crate::commands::execute(command, &mut out).expect("bench");
        assert_eq!(code, EXIT_OK);
        let value: serde_json::Value = serde_json::from_slice(&out).expect("bench json output");
        assert_eq!(value["generated"], true);
        assert!(value["bytes"].as_u64().expect("bytes") >= 1024 * 1024);
        assert!(value["lines"].as_u64().expect("lines") > 0);
        assert!(value["open_ms"].as_f64().is_some());
        assert!(value["stats_ms"].as_f64().is_some());
        assert!(value["viewport_ms"].as_f64().is_some());
        assert!(value["random_access_ms"].as_f64().is_some());
        assert!(value["search_ms"].as_f64().is_some());
        assert_eq!(value["search_query"], SEARCH_QUERY);
        assert!(value["search_matches"].as_u64().expect("matches") > 0);
        assert_eq!(value["memory_mapped"], true);
    }

    #[test]
    fn bench_on_existing_file_and_human_output() {
        let path =
            std::env::temp_dir().join(format!("ferrite-bench-user-{}.txt", std::process::id()));
        fs::write(&path, "alpha needle beta\nsecond line\n").expect("fixture");
        let args = vec![OsString::from("bench"), path.clone().into_os_string()];
        let invocation = parse(&args).expect("parse");
        let crate::args::Invocation::Command(command) = invocation else {
            panic!("expected bench command");
        };
        let mut out = Vec::new();
        let result = crate::commands::execute(command, &mut out);
        let _ = fs::remove_file(&path);
        assert_eq!(result.expect("bench"), EXIT_OK);
        let text = String::from_utf8(out).expect("utf-8");
        assert!(text.contains("Ferrite benchmark"));
        assert!(!text.contains("<generated>"));
        assert!(text.contains("1 matches for \"needle\""), "{text}");
        assert!(text.contains("memory mapped: yes"));
    }

    #[test]
    fn missing_bench_file_reports_io_error() {
        let args = vec![
            OsString::from("bench"),
            OsString::from("this-file-does-not-exist-ferrite.txt"),
        ];
        let invocation = parse(&args).expect("parse");
        let crate::args::Invocation::Command(command) = invocation else {
            panic!("expected bench command");
        };
        let mut out = Vec::new();
        let error = crate::commands::execute(command, &mut out).expect_err("missing file");
        assert!(matches!(error, CliError::Core(_)));
        assert_eq!(error.code(), "io_error");
    }
}
