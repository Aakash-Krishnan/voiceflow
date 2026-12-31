---
name: desktop-app-conventions
description: VoiceFlow's code conventions for React, TypeScript, Tauri 2 and Rust, including IPC, platform code, privacy, tests and the definition of done. Use when writing, reviewing or testing any code in this repo.
---

# VoiceFlow conventions

## Stack

- Frontend: React and TypeScript, built with Vite
- Styling: Tailwind CSS
- Desktop shell: Tauri 2, not Electron
- Native side: Rust, with tinyasr compiled in for speech recognition
- Storage: SQLite for history, dictionary and snippets; a JSON file for settings
- Tests: Vitest for logic, Playwright for the interface against a mocked backend, `cargo test` for Rust

## Where things go

| Path | Holds |
| --- | --- |
| `src/api.ts` | Every command and event type. The only file that calls `invoke` |
| `src/` | Screens, components and the Flow Bar |
| `src-tauri/src/lib.rs` | App setup and the command functions, kept thin |
| `src-tauri/src/dictation.rs` | The thread that records, inserts text while the user speaks, then cleans up and saves |
| `src-tauri/src/engine.rs` | Speech recognition on its own thread, and model downloads. Nothing else may use tinyasr's recognizer |
| `src-tauri/src/hold.rs` | When modifier-only push to talk starts and ends, as a pure state machine. `platform/*_keys.rs` feed it |
| `src-tauri/src/live.rs` | What may be inserted while the user is still speaking, as pure functions |
| `src-tauri/src/text.rs` | Cleanup, dictionary and snippets, as pure functions |
| `src-tauri/src/store.rs` | Everything saved to disk |
| `src-tauri/src/platform/` | All Windows and macOS code, behind the same functions |
| `vendor/tinyasr/` | A fixed copy of tinyasr. Do not edit it |

## Frontend and native layer

- Give every command a typed wrapper in `api.ts` that matches its Rust signature. Components never call `invoke`.
- A command returns `Result<T, String>`. The error is a sentence shown to the user: what happened and what to do.
- Validate in Rust. Frontend checks are only for convenience.
- Mark a command `async` if it touches disk, network, audio or the clipboard, so the window never freezes.
- Grant a window only the permissions it needs in `capabilities/`. Do not add a shell, file system or HTTP plugin for the frontend.
- Remove event listeners when a component unmounts.

## Rust

- No `unwrap` or `expect` on anything that can fail while the app runs. A poisoned lock and a fixed constant are the exceptions.
- Every `unsafe` block has a `SAFETY` comment.
- Never hold the database lock while doing other slow work.
- Undo side effects with `Drop`, such as muted sound, so that errors and cancelling undo them too.
- Start recording before loading a model. The first words matter most.

## Frontend

- Use function components, strict TypeScript and no `any`.
- Prefer state derived while rendering over an effect. Use an effect only to talk to something outside React.
- Handle loading, empty, error and success for every list and action.
- Use real buttons, labels and headings. Everything works by keyboard and in light and dark mode.
- The Flow Bar never takes keyboard focus from the app in use.
- Write interface text in plain words: "Speech model", not "TZF pack".

## Privacy

- Audio and text never leave the computer. The only network request is downloading a model the user chose, checked against its SHA-256.
- Never log transcripts, dictionary entries, snippets or clipboard contents.
- No analytics, accounts or remote fonts.

## Dependencies

- Check first whether Tauri, the standard library or an existing dependency already does it. New ones go through the `researcher` agent.
- Explain any change to `tauri.conf.json`, `capabilities/`, `Info.plist` or `build.rs` in your report.

## Tests

- Every bug fix has a test that failed before it.
- Test behaviour a user would notice, not implementation details.
- Tests use temporary folders and generated recordings, never the user's data.

## Definition of done

- The feature works in the real app on Windows. macOS is marked "not tested" until someone runs it there.
- `npm run check` passes.
- Failure cases show a useful message.
- `CLAUDE.md` and `README.md` are updated if behaviour, commands or structure changed.
