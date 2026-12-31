# Contributing

Thank you for helping. For a larger change, open an issue first so that we can agree on it before you write code.

## Set up

Follow "Build from source" in the [README](README.md), then run the same checks as CI:

```powershell
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

The tests copy a mock program (`examples/mock_oracle.rs`) under the names `imp.exe`, `exp.exe` and `sqlplus.exe`. **Never
point a test at a real Oracle database.**

## Where things are

| Path | What it holds |
| --- | --- |
| `src/workflow/` | The steps of an import and an export, and the rules that protect the user |
| `src/oracle.rs`, `src/process.rs` | Finding and running the Oracle tools |
| `src/validate.rs` | Checks for every value that reaches SQL, a parameter file or a path |
| `src/redact.rs`, `src/secret.rs` | Keeping passwords out of the output and logs |
| `src/profiles.rs`, `src/storage.rs`, `src/protect.rs` | Profiles in the encrypted settings file |
| `src/credentials.rs` | Passwords that version 0.1.0 kept in Windows |
| `src/update.rs`, `src/https.rs` | Finding, checking and installing a new version |
| `src/ui/` | The window |
| `tests/` | Whole runs and window tests |

## Rules that must hold

- Passwords go to the Oracle tools through stdin, never on a command line.
- Passwords and the text of SQL tasks never appear in the output or the logs.
- Every name is checked in `validate.rs` before it is used in SQL or in a parameter file.
- The workflow itself refuses a risky run that was not confirmed. A check in the window is not enough.
- An update is installed only from the official releases, after its checksum matches, and never during a run.
- An export never changes the source database and never overwrites a file.

## Code style

- Every function has a short `/** ... */` docblock that says what it does. Use it for important reasons too, instead of
  comments inside the function.
- Add or update a test when behaviour changes.

By contributing, you agree that your work is published under the [MIT License](LICENSE).
