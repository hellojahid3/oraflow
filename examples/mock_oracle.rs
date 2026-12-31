use std::fs;
use std::io::{BufRead, Read, Write};
use std::path::PathBuf;
use std::time::Duration;

struct Mock {
    folder: PathBuf,
    options: Vec<String>,
}

impl Mock {
    /**
     * Whether `mock.txt` holds this exact line.
     */
    fn on(&self, option: &str) -> bool {
        self.options.iter().any(|line| line == option)
    }

    /**
     * Every value given as `key=value` in `mock.txt`.
     */
    fn values<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a str> {
        self.options.iter().filter_map(move |line| line.strip_prefix(key)?.strip_prefix('='))
    }

    /**
     * Add one line to `calls.txt`.
     */
    fn record(&self, call: &str) {
        let mut file = fs::OpenOptions::new().create(true).append(true).open(self.folder.join("calls.txt")).unwrap();
        writeln!(file, "{call}").unwrap();
    }
}

/**
 * Act as the tool whose name this copy carries.
 */
fn main() {
    let exe = std::env::current_exe().unwrap();
    let folder = exe.parent().unwrap().to_path_buf();
    let options = fs::read_to_string(folder.join("mock.txt")).unwrap_or_default();
    let mock = Mock { folder, options: options.lines().map(String::from).collect() };
    let args: Vec<String> = std::env::args().skip(1).collect();
    match exe.file_stem().unwrap().to_str().unwrap() {
        "sqlplus" => sqlplus(&mock, &args),
        "imp" => transfer(&mock, &args, "Import"),
        _ => transfer(&mock, &args, "Export"),
    }
}

/**
 * Stand in for imp.exe and exp.exe: read `run.par`, then succeed, warn, fail or hang.
 */
fn transfer(mock: &Mock, args: &[String], kind: &str) {
    println!("{kind}: Release 11.2.0.4.0 - Production on Sun Dec 27 10:00:00 2026");
    if args == ["help=y"] {
        return;
    }
    mock.record(&format!("{kind} args: {}", args.join(" ")));
    let parameters = fs::read_to_string("run.par").unwrap();
    for line in parameters.lines() {
        mock.record(line);
    }
    let mut logon = String::new();
    std::io::stdin().lock().read_line(&mut logon).unwrap();
    println!("Username: Connected to: Oracle Database 11g");
    if mock.on("echo") {
        println!("debug {}", logon.trim());
    }
    let first = parameters.split('"').nth(1).unwrap();
    if kind == "Export" && !mock.on("tool=nofile") {
        fs::write(first, "EXPORT:V11.02.00 data").unwrap();
        if parameters.contains("FILESIZE=") {
            fs::write(first.replace(".dmp", "_02.dmp"), "more").unwrap();
        }
    }
    if mock.on("tool=hang") {
        println!("working");
        std::thread::sleep(Duration::from_secs(60));
    }
    if mock.on("tool=fail") {
        println!("{}-00056: ORACLE error 1555 encountered", if kind == "Import" { "IMP" } else { "EXP" });
        println!("ORA-01555: snapshot too old");
        println!("{kind} terminated unsuccessfully");
        std::process::exit(1);
    }
    println!(". . table EMP 14 rows");
    if mock.on("tool=warn") {
        println!("IMP-00041: Warning: object created with compilation warnings");
        println!("{kind} terminated successfully with warnings.");
        std::process::exit(3);
    }
    println!("{kind} terminated successfully without warnings.");
}

/**
 * Stand in for sqlplus.exe: read the script from stdin and print the configured answers.
 * They are lost unless SERVEROUTPUT is set after the logon.
 */
fn sqlplus(mock: &Mock, args: &[String]) {
    if args == ["-V"] {
        println!("SQL*Plus: Release 11.2.0.4.0 Production");
        return;
    }
    if mock.on("sqlplus=blocked") {
        println!("SP2-1503: Unable to initialize Oracle call interface");
        println!("SP2-0152: ORACLE may not be functioning properly");
        std::process::exit(1);
    }
    mock.record(&format!("sqlplus args: {}", args.join(" ")));
    let mut script = String::new();
    std::io::stdin().read_to_string(&mut script).unwrap();
    let logon = script.lines().find(|line| line.starts_with("CONNECT ")).unwrap();
    let admin = logon.ends_with("AS SYSDBA");
    if mock.on(if admin { "admin=denied" } else { "user=denied" }) {
        println!("ERROR:\nORA-01017: invalid username/password; logon denied\n\nSP2-0640: Not connected");
        return;
    }
    println!("ERROR:\nORA-28002: the password will expire within 7 days\n\nConnected.");
    for word in ["KILL SESSION", "DROP USER", "CREATE USER", "GRANT ", "CURRENT_SCHEMA", "TASK_"] {
        if let Some(at) = script.find(word) {
            mock.record(&format!("sql: {}", script[at..].lines().next().unwrap()));
        }
    }
    let session = script.split_once(logon).unwrap().1;
    if mock.on("silent") || !session.contains("SET SERVEROUTPUT ON") {
        println!("ORAFLOW_END");
        return;
    }
    if script.contains("ORAFLOW_DB=") {
        println!("ORAFLOW_DB={}", if admin && mock.on("admin=other") { "OTHER/H/X" } else { "TEST/H/X" });
        println!("ORAFLOW_VERSION={}", mock.values("version").next().unwrap_or("11.2.0.4.0"));
        println!("ORAFLOW_ROLES={}", if mock.on("role=none") { 0 } else { 1 });
        for user in mock.values("exists").filter(|user| script.contains(&format!("'{user}'"))) {
            println!("ORAFLOW_USER={user}");
        }
        for user in mock.values("system") {
            println!("ORAFLOW_SYSTEM={user}");
        }
    }
    if script.contains("ORAFLOW_NAME=") {
        for name in mock.values("name") {
            println!("ORAFLOW_NAME={name}");
        }
    }
    if script.contains("ORAFLOW_OBJECTS=") {
        println!("ORAFLOW_OBJECTS=12\nORAFLOW_INVALID=0");
    }
    if script.contains("ORAFLOW_EMPTY=") {
        for key in ["TABLE", "EMPTY"] {
            for name in mock.values(key) {
                println!("ORAFLOW_{key}={name}");
            }
        }
    }
    if script.contains("TASK_SECRET") {
        println!("private row value");
        println!("1 row updated.");
    }
    if script.contains("TASK_FAIL") {
        println!("ORA-00942: table or view does not exist");
        std::process::exit(1);
    }
    if script.contains("TASK_UNFINISHED") {
        return;
    }
    println!("ORAFLOW_END");
}
