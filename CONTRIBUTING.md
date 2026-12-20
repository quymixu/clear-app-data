# Contributing

Keep changes small and focused. Explain the user-visible behavior and include a regression test when the change affects scanning, backup, registry handling, or process control.

Run these checks from an x64 Visual Studio Developer PowerShell with stable Rust (MSVC) and the Windows SDK installed.

```powershell
cargo fmt --all -- --check
cargo clippy --locked --release --all-targets -- -D warnings
cargo test --locked --release
```

Please do not include credentials, personal data, generated build output, or files from `target/` in a change.
