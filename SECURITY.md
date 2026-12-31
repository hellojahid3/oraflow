# Security

## Report a problem

Please do not open a public issue. On GitHub, open the **Security** tab of this repository and choose **Report a
vulnerability**. Say which version you use and how to repeat the problem. Leave out real passwords, host names and dump
files.

Only the latest release gets fixes.

## What to know

- Options are encrypted with Windows data protection. Any program that runs under your Windows account can read them.
- SQL tasks run as SYSDBA. Only run scripts that you trust.
- OraFlow runs exactly the SQL text you confirmed. Files that your script loads with `@other.sql` are read when the script
  runs, so they are not covered by that check.
- Updates come over HTTPS from the releases of this repository, and are installed only when they match the SHA-256
  checksum that GitHub gives. The files are not signed, so this does not protect against a stolen GitHub account.
- Dump files are not encrypted.
