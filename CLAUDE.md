# VoiceFlow

A free dictation app for Windows and macOS. Hold a shortcut, speak, and cleaned-up text appears in the app you are using. Everything runs on the user's computer.

"VoiceFlow" is a working name.

## V1 scope

In: push to talk, hands-free mode, Flow Bar (with a small resting pill that stays on screen), live text while speaking (in the bar only where there may be no text box), pasting into any app, history (search, copy, replay, retry), dictionary, snippets, choice of language and microphone (or auto-detect among the languages the user speaks), simple cleanup, custom shortcuts, start at login, sounds, muting other audio.

Later: AI rewriting, writing styles, transforms, Command Mode, learning words automatically, reading context from other apps, mouse buttons, scratchpad, statistics.

Not planned: accounts, cloud sync, teams, billing, meeting recording.

## Decisions already made

- We write our own app. TinyVoice and Wispr Flow are references for behaviour only.
- Tauri 2 with React and TypeScript. Rust runs tinyasr directly.
- In hands-free mode, text is typed into the app while the user speaks. Text already typed is never changed or deleted. Push to talk is Ctrl+Shift on Windows and Fn on macOS by default: hold it to talk, tap it twice for hands-free, tap once to finish. On Windows, text is typed while it is held: the system is told the keys are up first. A push-to-talk shortcut with a main key and modifiers inserts when the keys are released.
- The words go into the text box that has the keyboard, and the Flow Bar stays small. With no text box it shows them and copies them at the end; if that can't be told, it does both. A password box gets them typed at the end, and nothing is kept. Only the kind and state of the control are looked at, never its text. Reading context from other apps stays out of V1.
- One language per dictation: chosen by the user (English by default), or, if they turn auto-detect on, found at its start among the languages they speak.
- `engine.rs` hides tinyasr, so another model such as Parakeet can be added.

Ask Sky before changing any of these.

## Workflow

| Situation | Use |
| --- | --- |
| New dependency, model, platform API or architecture choice | `researcher`, then decide |
| A feature or fix | `builder` |
| After every feature or fix | `tester` |
| A failure the tester found | `builder`, then `tester` again |
| A small text or style change | Edit directly, then run the checks |

- Give each agent the goal, the files involved and what done looks like. They cannot see the conversation.
- Only one agent edits files at a time.
- Read the diff and the command output before accepting an agent's report.

All code follows the `desktop-app-conventions` skill.

## Branches

- `main` is production. `staging` is pre-production. Nobody pushes to either directly.
- Work on `feature/...`, `fix/...` or `chore/...` branches, made from the latest `staging`.
- Open a pull request into `staging`. When `staging` has been tried and is ready to release, open one from `staging` into `main`.
- The checks must pass before merging. Merge features into `staging` with a squash, and `staging` into `main` with a merge commit, so that the two stay in step.
- Sky reviews the changes on this computer before they are committed. Sky merges, or tells Claude to.
- GitHub enforces this with a ruleset on each branch: no direct or forced pushes, no deleting, and both checks must pass. A hook in `.githooks/` refuses such a push earlier, on a computer where `npm install` has run.
- The repository is public: never commit personal details, keys, recordings or dictated text.

## Commands

| Command | Does |
| --- | --- |
| `npm run tauri dev` | Runs the app with live reload |
| `npm run typecheck` | Checks TypeScript |
| `npm run lint` | Checks the frontend's code style |
| `npm test` | Runs the Vitest tests |
| `npm run test:ui` | Runs the Playwright tests against a mocked backend |
| `npm run check:rust` | Runs Rust formatting, Clippy and tests |
| `npm run check` | Runs all of the checks above |
| `npm run tauri build` | Makes the installer |

In a debug build, `VOICEFLOW_TEST_WAV=<file>` replaces the microphone with a 16 kHz mono WAV file.

## Rules

- Do not install a dependency without checking the alternatives.
- Explain every change to native configuration.
- Every fix includes a regression test.
- Report the commands you ran and their results.
- Never commit or push on your own. Leave the finished work as uncommitted changes, say what to look at, and wait: Sky reviews the code first and then says when to commit and push. This holds for every change, however small.
