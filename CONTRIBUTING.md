# Contributing to Picasa-Agent

Thank you for your interest in contributing to **Picasa-Agent**!

## Development Setup

1. **Prerequisites:** Node.js 20+, Rust stable (MSVC toolchain on Windows), Edge WebView2 Runtime, and optional FFmpeg on `PATH`.
2. **Clone & Install:**
   ```powershell
   git clone https://github.com/KPrathamesh-27/Picasa-Agent.git
   cd Picasa-Agent
   npm install
   ```
3. **Run in Dev Mode:**
   ```powershell
   npm run tauri dev
   ```

## Verification Before Opening a PR

All pull requests must pass both the Rust workspace suite and frontend checks:

```powershell
cargo test --workspace
npm test
npx tsc --noEmit
npm run build
```

## Engineering Guidelines

- **Original Media Safety:** Scanning, thumbnailing, duplicate detection, and AI inference must remain strictly read-only on user media.
- **Database Integrity:** Use forward-only SQLite migrations in `crates/catalogue` and keyset pagination for gallery queries.
- **Typed IPC:** Keep persistent logic in Rust and expose typed Tauri commands to React.
- **Zero-Bloat Diffs:** Keep changes minimal, cohesive, and covered by unit/integration tests.
