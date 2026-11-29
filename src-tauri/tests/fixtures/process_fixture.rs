use std::{
    env,
    io::{self, Write},
    process::{Command, Stdio},
    thread,
    time::Duration,
};

fn main() {
    let mut args = env::args_os();
    let executable = args.next().expect("fixture executable");
    let mode = args
        .next()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();

    match mode.as_str() {
        "capabilities" => {
            let tool = std::path::Path::new(&executable)
                .file_stem()
                .and_then(|value| value.to_str())
                .unwrap_or("vr");
            let fixture = include_str!("../../tests/fixtures/protocol/capabilities-v1.json")
                .replace("\"vr\"", &format!("\"{tool}\""));
            print!("{fixture}");
        }
        "--version" => {
            let tool = std::path::Path::new(&executable)
                .file_stem()
                .and_then(|value| value.to_str())
                .unwrap_or("vr");
            println!("{tool} 0.1.0");
        }
        "json" => println!(r#"{{"ok":true,"value":"fixture"}}"#),
        "jsonl" => {
            println!(r#"{{"type":"started"}}"#);
            io::stdout().flush().unwrap();
            thread::sleep(Duration::from_millis(120));
            println!(r#"{{"type":"progress","percent":50}}"#);
            io::stdout().flush().unwrap();
            thread::sleep(Duration::from_millis(120));
            println!(r#"{{"type":"completed"}}"#);
        }
        "jsonl-unknown" => {
            println!(r#"{{"type":"future_event","value":1}}"#);
            println!(r#"{{"type":"completed"}}"#);
        }
        "jsonl-no-completed" => println!(r#"{{"type":"started"}}"#),
        "malformed" => println!("not-json"),
        "stderr" => eprintln!("fixture error"),
        "huge" => {
            let block = vec![b'x'; 8192];
            for _ in 0..1024 {
                if io::stdout().write_all(&block).is_err() {
                    break;
                }
            }
        }
        "huge-stderr" => {
            let block = vec![b'e'; 8192];
            for _ in 0..1024 {
                if io::stderr().write_all(&block).is_err() {
                    break;
                }
            }
        }
        "non-utf8" => {
            io::stdout().write_all(&[0xff, 0xfe, 0xfd]).unwrap();
        }
        "echo-args" => {
            let values = args
                .map(|value| value.to_string_lossy().into_owned())
                .collect::<Vec<_>>();
            println!("{}", serde_json::to_string(&values).unwrap());
        }
        "print-env" => {
            let key = args.next().unwrap_or_default();
            println!("{}", env::var_os(key).is_some());
        }
        "hang" => loop {
            thread::sleep(Duration::from_secs(1));
        },
        "spawn-child" => {
            // This fixture intentionally leaves the child attached so the
            // process-runner tests can verify whole-group termination.
            let marker = args.next().expect("marker path");
            #[allow(clippy::zombie_processes)]
            let _child = Command::new(executable)
                .arg("delayed-marker")
                .arg(marker)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            loop {
                thread::sleep(Duration::from_secs(1));
            }
        }
        "delayed-marker" => {
            let marker = args.next().expect("marker path");
            thread::sleep(Duration::from_millis(800));
            std::fs::write(marker, b"child survived").unwrap();
        }
        other => {
            eprintln!("unknown fixture mode: {other}");
            std::process::exit(2);
        }
    }
}
