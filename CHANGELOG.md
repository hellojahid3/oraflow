# Changelog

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
