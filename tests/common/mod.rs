use std::fs;

use oraflow::model::{Connection, Settings};

/**
 * A folder with mock Oracle tools and a dump file, and settings that use them.
 */
pub fn mock_tools(options: &str) -> (tempfile::TempDir, Settings) {
    let dir = tempfile::Builder::new().prefix("ora flow").tempdir().unwrap();
    let mock = std::env::current_exe().unwrap();
    let mock = mock
        .ancestors()
        .map(|folder| folder.join("examples/mock_oracle.exe"))
        .find(|path| path.is_file())
        .expect("run `cargo test` so that the mock example is built");
    let mut settings = Settings::default();
    for (name, slot) in [
        ("imp.exe", &mut settings.tools.imp),
        ("exp.exe", &mut settings.tools.exp),
        ("sqlplus.exe", &mut settings.tools.sqlplus),
    ] {
        let path = dir.path().join(name);
        fs::copy(&mock, &path).unwrap();
        *slot = Some(path);
    }
    fs::write(dir.path().join("mock.txt"), options).unwrap();
    fs::write(dir.path().join("a.dmp"), "\u{3}EXPORT:V11.02.00 data").unwrap();
    fs::create_dir(dir.path().join("out")).unwrap();
    let connection =
        |user: &str| Connection { user: user.into(), host: "db".into(), database: "TEST".into(), ..Default::default() };
    settings.admin_uses_password = true;
    settings.admin = connection("SYS");
    settings.import_connection = connection("loader");
    settings.export_connection = connection("reader");
    settings.import.dump = dir.path().join("a.dmp").display().to_string();
    settings.import.from_user = "HR".into();
    settings.export.owners = "HR".into();
    settings.export.path = dir.path().join("out/x.dmp").display().to_string();
    (dir, settings)
}
