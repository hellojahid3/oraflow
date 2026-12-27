<p align="center"><img src="assets/oraflow.png" width="96" alt=""></p>
<h1 align="center">OraFlow</h1>
<p align="center">A small Windows app that imports and exports classic Oracle dump files.</p>

OraFlow is a window around Oracle's own `imp.exe`, `exp.exe` and `sqlplus.exe`. It checks everything first, asks before
anything risky, and shows each step while it runs.

> [!WARNING]
> OraFlow can drop database users. The automated tests use mock Oracle tools, not a real database. Try it on a test
> database before you use it on data that matters.

## Screenshots

| Import | Confirm a risky run |
| :---: | :---: |
| ![Import screen with a dump file and the planned steps](docs/screenshots/import.png) | ![Dialog that asks to confirm dropping a user and running SQL](docs/screenshots/confirm.png) |
| **Follow every step** | **Export** |
| ![Finished import with the time of each step](docs/screenshots/run.png) | ![Export screen with the file name and free disk space](docs/screenshots/export.png) |

The screenshots use demo data and mock Oracle tools. The app follows the light or dark theme of Windows.

## Features

**Import**
- Import a full dump, one schema or selected tables. Drop a `.dmp` file on the window or browse for it.
- Import into the same user, another user, a new user, or a user that is dropped and created again.
- Run your own SQL tasks as SYSDBA after the import, in the order you choose.

**Export**
- Export schemas, tables or the full database, with a suggested file name.
- See the free space on the drive before you start.
- Import the new dump next with one click.

**Safety**
- Dropping a user and running SQL tasks need a separate tick, and the import engine checks it too, not only the window.
- An existing dump file is never overwritten, and an export runs only reading SQL.
- Oracle's own accounts, such as `SYS` and `SYSTEM`, cannot be chosen as a target.
- Only one run at a time, and every run has its own log with passwords removed.

## Requirements

- Windows 10 or 11, 64-bit
- `sqlplus.exe`, plus `imp.exe` to import and `exp.exe` to export, from an Oracle client or database installation

Data Pump files (`expdp` and `impdp`) are not supported.

## Install

1. Download the zip file from the **Releases** page of this repository.
2. Unpack it to a folder you can write to, such as `D:\OraFlow`. Do not use `Program Files`, because the app keeps its
   settings beside `oraflow.exe`.
3. Start `oraflow.exe`.

The program is not signed, so Windows may show an "Unknown publisher" warning the first time.

## Quick start

1. Open **Connections**. OraFlow looks for the Oracle tools on `PATH`; choose them yourself if they are not found.
2. Fill in the accounts you need, then press **Test**.
3. Open **Import** or **Export**, choose the file, and press the Execute button.
4. Read the summary, set the ticks it asks for, and start.

**Save options** on a screen keeps its values for the next time.

## Where data is kept

| What | Where |
| --- | --- |
| Options | `oraflow.dat` beside the app, encrypted for your Windows account |
| Password for a new database user | In `oraflow.dat`, when you save the import options |
| Admin, import and export passwords | Windows Credential Manager, as `OraFlow/admin`, `OraFlow/import` and `OraFlow/export` |
| Logs | `%LOCALAPPDATA%\OraFlow\logs` |

Set the `ORAFLOW_DATA_DIR` environment variable to keep options and logs in another folder.

A `.dmp` file is **not encrypted** and may hold sensitive data. Keep it somewhere safe.

## Build from source

You need stable [Rust](https://rustup.rs) and the "Desktop development with C++" workload of the Visual Studio Build
Tools, with a Windows SDK.

```powershell
cargo build --release
```

The program is then `target\release\oraflow.exe`.

```powershell
cargo test
```

The tests need no Oracle software. See [CONTRIBUTING.md](CONTRIBUTING.md) for how the code is laid out.

## Contributing

Bug reports and pull requests are welcome. Report security problems privately, as described in
[SECURITY.md](SECURITY.md).

## License

[MIT](LICENSE). Oracle is a registered trademark of Oracle and/or its affiliates. OraFlow is an independent project. It
is not made or endorsed by Oracle, and it does not include any Oracle software.
