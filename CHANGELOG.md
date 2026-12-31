# Changelog

## 0.3.0 - 2026-12-31

- Retry after a failure. The checks run again, then the import goes on at the step that failed. You can correct a SQL task
  first, and tasks that are done are not repeated. An import that recreates its user starts again with an empty user, and a
  failed export starts again with a new file name.
- SQL tasks run in the target schema, so `UPDATE users` finds the imported table without a schema name. A task that calls
  something of `SYS` without a public name, such as `UTL_RECOMP`, now needs the `SYS.` prefix.
- The dump file to import is no longer saved with the options. You choose it for every import.

## 0.2.0 - 2026-12-31

- Updates inside the app: OraFlow looks for a new version when it starts, and one click downloads, checks and installs it.
  It never restarts during a run or drops unsaved changes. A cog at the right of the tabs opens the version and a button to
  check. "What's new" shows what the new version changes.
- A dot on the Import or Export tab marks a run that is going on.

## 0.1.1 - 2026-12-29

- Profiles: keep connections, passwords, options and SQL tasks for several databases or projects, and switch between
  them on the Profiles tab. Your current settings become the profile "Default".
  A new profile can copy another one, and a profile can be reset.
- Admin, import and export passwords moved from Windows Credential Manager into the encrypted `oraflow.dat`.
- Post script: icon buttons that stay in one row, also when a task has a long name or path.
- An export file name prefix in the advanced options, saved with the profile.
- Icons on the buttons that start, save, browse, test, add or delete something.
- OraFlow opens as administrator, which `sqlplus.exe` of Oracle 10g needs (`SP2-1503`). Files cannot be dropped on such a
  window, so choose the dump file with the button.
- Connection checks set their output after the logon, and show what SQL*Plus said when the answer is missing.

## 0.1.0 - 2026-12-27

First public release.

### Import

- Import a full dump, one schema or selected tables with `imp.exe`.
- Import into the same user, another user, a new user, or a user that is dropped and created again.
- Run your own SQL tasks as SYSDBA after the import.

### Export

- Export schemas, tables or the full database with `exp.exe`.
- Suggested file names, a free space check, and split dump files.
- Import the new dump next with one click.

### Safety

- Dropping a user and running SQL tasks must be confirmed first.
- Existing dump files are never overwritten, and Oracle's own accounts are protected.
- Options are encrypted. Admin, import and export passwords are kept in Windows Credential Manager.
- Every run has its own log, with passwords removed.

### Known limits

- Data Pump files (`expdp` and `impdp`) are not supported.
- The automated tests use mock Oracle tools. Try the app on a test database first.
- The program is not signed, so Windows may show an "Unknown publisher" warning.
