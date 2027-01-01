# VoiceFlow

A free dictation app for Windows and macOS. Hold a shortcut, speak, and cleaned-up text appears in the app you are
using while you talk. Speech is recognized on your computer. "VoiceFlow" is a working name.

Windows is the platform being developed on. macOS is **not tested** yet.

## Install on Windows

You need 64-bit Windows 10 or 11, a microphone and about 100 MB of space. No account and no administrator rights are
needed.

1. Run `VoiceFlow_<version>_x64-setup.exe`.
2. Windows may say "Windows protected your PC", because the installer isn't signed with a paid certificate yet. If you
   got the file from someone you trust, choose **More info**, then **Run anyway**.
3. If the PC doesn't have Microsoft's WebView2, which most have, the installer downloads it.
4. When VoiceFlow opens, click into any text box, hold Ctrl+Shift and speak.

English, Russian and Ukrainian work right away, without internet. Other languages are downloaded when you choose them,
and so is [English Plus](#english-plus), a much more accurate English model (528 MB).

To update, quit VoiceFlow from its icon near the clock and run the newer installer: history and settings are kept. To
remove it, use Windows Settings > Apps. The uninstaller asks whether to delete your dictations and settings too.

To make the installer yourself: `npm run tauri build -- --bundles nsis`. It ends up in
`src-tauri/target/release/bundle/nsis/`.

## Shortcuts

| Action | Default on Windows | Default on a Mac |
| --- | --- | --- |
| Push to talk (hold while you speak) | Ctrl+Shift | Fn (🌐) |
| Hands-free | tap Ctrl+Shift twice, tap once to finish | tap Fn twice, tap once to finish |
| Hands-free, another way (press to start, press again to finish) | Ctrl+Alt+Shift+Space | Ctrl+Option+Shift+Space |
| Paste last dictation | Ctrl+Alt+Shift+V | Ctrl+Option+Shift+V |
| Copy last dictation | Ctrl+Alt+Shift+C | Ctrl+Option+Shift+C |
| Cancel a dictation, also while it says "Writing…" | Esc or ✕ | Esc or ✕ |

All but Esc can be changed in Settings. Push to talk can be two or more modifiers alone (or Fn on a Mac), which also
gives the double-tap, or an ordinary shortcut such as Ctrl+Shift+Space or F8, which doesn't. An ordinary shortcut needs
Ctrl, Alt or the Windows/Command key, unless it is a function key.

With modifiers alone:

- It starts once the keys have been down, with no others, for a fifth of a second. A shorter press is a tap.
- Pressing another key or a mouse button with them means you wanted another shortcut, such as Ctrl+Shift+T:
  VoiceFlow does nothing, or silently drops the dictation that just began, and the key works as usual. Once text has
  been typed, other keys are ignored.
- Esc cancels, also while you hold the keys.
- On Windows, this works through a low-level keyboard hook. It sees every key press, as it must, but looks only at
  whether it is a modifier, Esc or something else. No key is recorded, kept or logged. It does not see keys pressed
  in apps running as administrator, so use the hands-free shortcut there.
- On a Mac (**not tested**) VoiceFlow needs the Accessibility permission for it, the same one pasting needs: System
  Settings > Privacy & Security > Accessibility, then quit and reopen VoiceFlow. Set System Settings > Keyboard >
  "Press 🌐 key to" to "Do Nothing", or macOS also opens the emoji picker or starts its own dictation.

### A mouse button

"Mouse button" in Settings makes the middle button or a side button (Back or Forward) a second push to talk, beside the
keys. It is off by default. Hold it to talk, or double-click it for hands-free and click once to finish; a single click
does nothing. Esc cancels.

- On Windows the chosen button no longer does its usual job in other apps, such as Back in a browser. VoiceFlow watches
  the mouse with a low-level hook only while a button is chosen, and records nothing. It doesn't see the button over
  apps running as administrator. A side button that your mouse's own software turns into keys can't be chosen this way.
- On a Mac (**not tested**) the button still does its usual job as well, and needs the same Accessibility permission.

One dictation can be up to 20 minutes long. A cancelled dictation is not saved, and
nothing more is inserted or copied. Starting a
dictation stops a retry that is still running. If you still hold Ctrl, Alt, Shift or the Windows key two seconds
after finishing, the text is left on the clipboard instead of being pasted.

After pasting, VoiceFlow puts back what you had copied (but not when it copied the text for you to paste yourself): text (with its formatting), a picture or files. It can't put
back other formats (such as spreadsheet cells or drawing shapes, which come back as plain or formatted text or a
picture), attachments that aren't files on disk, or that files were cut rather than copied.

## The pill

A small pill stays on screen while VoiceFlow runs, also when it starts at sign-in, so you can see it is ready. Beside
it (below it at the left or right of the screen) a small round button shows the language you speak, such as EN. Neither
takes the keyboard from the app you are using, except while the list of languages is open.

- Point at the pill for a microphone button, which starts a hands-free dictation, and a reminder of your push-to-talk
  keys. Point at the language to see its name.
- Drag either to the bottom, the left or the right of any screen; they snap to the middle of that side and stay there
  after a restart. If that screen is gone, they come back on the main one.
- The Flow Bar opens from the same side, on the screen the pointer is on, and goes back to the pill when it is done.
- The pill turns red when VoiceFlow can't be used as set up, such as when a shortcut is taken; point at it for the
  reason.
- On Windows both hide while the app in front fills its screen (a video, a game, a slide show), and in presentation
  mode. A full-screen app on a screen you are not working in doesn't hide them.

Turn them off with "Always show the bar" in Settings: the Flow Bar then appears only while you dictate.

### Choosing the language

Click the language button for a list: first the languages that are ready, then all the others with the size of their
download. Each dictation uses one language; English is the default, chosen by hand, and
is included, with Russian and Ukrainian. Auto-detect is at the top of the list.

- Type to search by the English name, the language's own name (such as Deutsch or हिन्दी) or its code; accents and
  capitals don't matter. Up and Down move, Enter chooses, Esc clears the search and then closes the list.
- While the list is open, what you type goes to the search box. When it closes, the keyboard goes back to the app you
  were in. Clicking anywhere else closes it, and so does starting a dictation, whose text goes to that app. If Windows
  doesn't let VoiceFlow take the keyboard, the list still works with the mouse.
- Click a ready language to switch at once.
- Click another to download its speech model (about 30 to 40 MB, once). Several languages can share one model. You can
  close the list and keep dictating in the current language: a ring around the language button shows how far the
  download is, and VoiceFlow switches when it is done, unless you have picked another language meanwhile. If it fails,
  the button shows "!" and the list says why and offers to try again.
- If the model of your language is missing or damaged, the button shows "!", the pill turns red and offers to download
  it again.

The same choice is in Settings, and the two stay in step.

### English Plus

English Plus, directly under English in both lists, is a bigger speech model that gets far more words right. The button
then says "EN+".

- It is a 528 MB download, once, and uses about 1 GB of memory while it works. The memory is given back after ten
  minutes without a dictation, and when you choose another language. It is English only.
- With "Type while I speak" on, it goes over what you have said again and again, and types the words that two passes in
  a row agree on, and sooner a word that the small model heard the same: usually about 2 seconds behind your voice,
  and longer after a pause. A word can still turn out
  differently once more is heard; what was typed stays, and History has the final words. With typing off, and for Retry,
  it writes the recording in pieces of at least about 9 seconds. Until then the bar can show words that aren't settled.
- It works the processor hard while you speak.
- With auto-detect, English is recognized with English Plus if you have ticked it under "Languages I speak".
- Your dictionary's replacements apply, but it can't be told to listen for your words, as the small model can. Give a
  word it gets wrong a "heard as" spelling.
- If its file is missing or damaged, or it can't run, the small English model is used instead and the bar says so.
- It is not offered on processors without AVX2, FMA, F16C and BMI2 (most made before 2013).

### Auto-detect

VoiceFlow can find out at each dictation which of **your** languages you are speaking. The button then says "Auto".

- "Languages I speak", in Settings, is what it chooses from. It starts with your language and English, and a language
  you choose by hand joins it. Only languages whose model is on your computer count; removing a model removes its
  languages. It needs two that sound different: variants such as two kinds of Arabic count as one.
- It listens to about a second and a half of speech before it decides, and longer (up to about four) when unsure, so
  the first words appear about a second later than with a fixed language. Very short or unclear speech is taken to be
  in the language you used last. The whole dictation stays in the language chosen, and the bar names it.
- A download that finishes while Auto is on adds its language and leaves Auto on. Choosing a language by hand turns it
  off.
- A wrong guess is possible. It has been tried with English recordings only; telling other languages apart is **not
  tested**. If it happens, use Retry in History or choose the language by hand.

## Text while you speak

On Windows, VoiceFlow looks at what has the keyboard while you dictate, and the Flow Bar follows:

| What has the keyboard | While you speak | When you finish |
| --- | --- | --- |
| A text box | Your words are typed into it. The bar is small: cancel, waveform, time, finish | "Done" |
| No text box (the desktop, a web page, a button, an app running as administrator, VoiceFlow's own window, other than the scratchpad) | The bar shows the words; nothing is typed | All of it is copied: "Copied. Click a text box and press Ctrl+V." It stays on the clipboard |
| It can't tell (such as a spreadsheet cell, or an app that doesn't say) | Typed as usual, and the bar shows the words too | "Done", with a **Copy** button for 4 seconds in case they didn't appear |
| A password box | Nothing is typed or shown | Typed in, never copied. Nothing is kept in History and no recording is saved |

- Click a text box during a dictation that began without one, also in another app, and everything said so far goes into
  it, followed by the rest.
- Once a dictation has had a text box, or typed anything, it stays with that window. Go elsewhere and typing waits and
  the bar shows the words; come back and it adds what is missing. A text box in another window doesn't get them, so
  nothing is written twice. If you finish elsewhere, what is missing is copied.
- A change takes about half a second to be noticed. A password box counts for the rest of that dictation.
- To find out, VoiceFlow asks Windows (UI Automation and the text cursor) what kind of control has the keyboard: its
  type, class name, and whether it is read-only or a password box. It never reads the text in it or its name, and asks
  only while you dictate. Asking makes Chromium-based apps switch their accessibility support on.
- On a Mac this is not done yet: it always types and shows the words, and offers **Copy**.

The words are typed a little behind your voice, usually about a second: each waits until the recognizer has heard it
the same way three times running, and the last words of a sentence come when you pause. English Plus takes longer (see
[English Plus](#english-plus)). This works
hands-free, while you hold modifiers alone on Windows, and with Fn on a Mac. On Windows, VoiceFlow first tells the
system that the keys you hold are up, so that typing doesn't trigger shortcuts. A push-to-talk shortcut with modifiers
and a main key, such as Ctrl+Shift+Space, inserts the words when you let go, and so do modifiers other than Fn on a Mac;
the bar then always shows them. Turn typing off with "Type while I speak" in Settings.

In the dimmed part of the bar's words, the recognizer may still change its mind. The bar grows to five lines, then
scrolls: it follows the newest words until you scroll up, and again once you are back at the bottom or press "Jump to
latest".

- Typing also waits while you hold Ctrl, Alt, Shift or the Windows key (other than for push to talk, as above).
- With push to talk, clicking a text box in the first second or two, before any word has settled, still counts as
  another shortcut and drops the dictation.
- VoiceFlow never deletes or changes what it has typed, since you may have moved the cursor. If it later hears a word
  differently, the word already typed stays, so what was typed can differ a little from what History keeps.
- A snippet with several lines is pasted rather than typed, so that a line break never sends a chat message. In a
  password box line breaks become spaces.
- Cancelling keeps what was already typed. Nothing is added to History or the clipboard.

## Correcting a dictation

Press **Edit** on a dictation in History to fix its text, then **Save** (Ctrl+Enter, or Cmd+Enter on a Mac). **Cancel**
or Esc leaves it as it was. The recording stays, and **Retry** replaces the text as usual.

When a change looks like a word that was heard wrong, such as a name, VoiceFlow asks below the dictation: "Always write
“Raghunathan” instead of “Gunathan”?" Nothing is added to the dictionary unless you choose **Add to dictionary**. Since
a dictionary word applies to every later dictation, it asks only when fairly sure: not for ordinary words ("there" and
"their"), punctuation, numbers or rewrites, and at most three times for one edit. It can still be wrong, so read before
you add; a word can be removed in the Dictionary tab. The list of ordinary words is English, so in other languages it
asks less often, and not at all for languages written without spaces, such as Chinese, Japanese and Thai.

Languages whose script has no capital letters, such as Hindi and Tamil, get no suggestions. Nor does a word of three
letters or fewer, a phrase of ordinary words only ("read me"), or a change of capitals without one inside the word
("settings" to "Settings"). You can add any of these words by hand in the Dictionary tab.

**Other apps are never read.** VoiceFlow only compares the text before and after an edit you make in History. It does
not see corrections you make where the text was typed. Turn the questions off with "Suggest words from my corrections"
in Settings.

## Scratchpad

The Scratchpad tab holds plain-text notes, for when you don't want to write into another app. Click in a note and type,
or dictate as anywhere else: push to talk, hands-free, the pill and "Paste last" all work there. Text goes into
VoiceFlow only while the note's text has the focus, never into its search box or settings. History keeps each dictation
as usual.

Notes are saved by themselves, shortly after you stop typing and when you leave the note or the window. If saving fails,
the page says so and keeps your text while VoiceFlow runs. "Delete all" in Settings deletes history, not notes.

## Statistics

The Statistics tab shows the words you dictated today, this week (from Monday) and in total, the number of dictations,
your speaking speed, the days in a row with a dictation, the time saved against typing at 40 words a minute, and a chart
of the last 14 days. It is counted on your computer from History when you open the page: nothing extra is recorded, and
deleting dictations lowers the numbers. Password box dictations are not in History, so they don't count.

- Words are what stands between spaces; list markers don't count. In Chinese and Japanese each character counts as a
  word, and in Thai, Lao, Khmer and Burmese about four characters do, so these numbers are rough.
- Speaking speed is over the whole recording, pauses included. Dictations without a length, or faster than 400 words a
  minute (such as a long snippet), are left out of the speed and the time saved.

## Smart formatting

In English, VoiceFlow writes some things the way you mean them:

| You say | You get |
| --- | --- |
| "Let's meet on Thursday, no, I meant Friday" | Let's meet on Friday |
| "Things to buy. Bullet point milk. Bullet point eggs." | A bulleted list |
| "First, open the app. Second, click Settings." | A numbered list |
| "Hi Sam. New line. Thanks for the update." | A line break ("new paragraph" leaves an empty line) |

Corrections work for days, dates, times, numbers in figures, and names after "I mean". When VoiceFlow isn't sure, it
leaves your words as they are. A short pause before and after "new line" and "bullet point" helps it. While text is
typed as you speak, words that may still change wait a moment: after "First," up to about 17 words.

The speech models often mishear "bullet point", especially said quickly:

- "Bullet points" and a few usual mishearings (such as "brief point" or "Gillette pawn") count too, at the start of a
  sentence or where a second item follows. In an ordinary sentence they stay as they are ("Bullet points are useful",
  "charts, bullet points, and photos").
- A dictation can end with the command, set off by a pause, or be only it: "bullet point" starts a list item ("- "), "new line" and "new
  paragraph" start a new line. Speak the item in your next dictation.
- With English Plus, where the small model heard "bullet point", "new line" or "new paragraph", that is what is written.

You can turn this off in Settings.

### Press Enter

Turn on "Press Enter when I say so" (off by default, English only) and end a dictation with "press enter": the words
are left out, and Enter is pressed once the text is in, which sends a chat message. Said alone, it just presses Enter.
Elsewhere in a dictation the words stay, and so they do in a question ("Should I press enter?"), after "don't",
"not", "never", "should" or "can" in the same sentence, when "to", "I", "you" or "we" runs straight into them ("When
you press enter", but "Thank you, press enter" and "see you press enter" do press it), and across two sentences ("in
the press. Enter."). A snippet of your own called "press enter" comes first. Note that a sentence
which happens to end with "... then press enter" presses it too.

Enter is pressed only when the text went into the app: not when it was copied instead, not after a cancel, and never in
a password box. If the text went in but Enter couldn't be pressed, the bar says so. History keeps the text without the words, and Retry never presses Enter.

## Run it

You need Node.js 24, Rust (1.101 or newer) with `rustfmt` and `clippy`, and Tauri's
[system requirements](https://tauri.app/start/prerequisites/) (on Windows: the MSVC build tools and WebView2). You also
need [CMake](https://cmake.org/download/) on your `PATH`, which builds the engine of English Plus
([transcribe.cpp](https://github.com/handy-computer/transcribe.cpp)) from source. The processor instructions it is built
for are set in `.cargo/config.toml`.

```sh
npm install
npm run tauri dev
```

The first build takes several minutes. In a debug build, `VOICEFLOW_TEST_WAV=<file>` replaces the microphone with a
16 kHz mono WAV file.

## Test

| Command | Does |
| --- | --- |
| `npm run check` | Everything below |
| `npm run typecheck` | Checks TypeScript |
| `npm run lint` | Lints the frontend |
| `npm test` | Runs the Vitest tests |
| `npm run test:ui` | Runs the Playwright tests against a mocked backend |
| `npm run check:rust` | Rust formatting, Clippy and tests |

The interface tests use the Chromium named in `PLAYWRIGHT_CHROMIUM`, else Microsoft Edge on Windows, else
Playwright's own browser (`npx playwright install chromium`).

To measure recognition speed on your own 16 kHz WAV files:

```sh
cd src-tauri
VOICEFLOW_BENCH=<folder> cargo test --release -- --ignored --nocapture
```

## Build

```sh
npm run tauri build
```

This makes an installer (NSIS on Windows, a disk image on macOS 13.3 or newer). The installer is not signed.

## Privacy

- Audio and text stay on your computer. There are no accounts, analytics or remote fonts.
- VoiceFlow goes online only to download a language you choose, from tinyasr's repository on GitHub, or English Plus
  from Hugging Face. The file is checked against its SHA-256. English, Russian and Ukrainian are included.
- History, the dictionary, snippets, notes and settings are kept in the app's local data folder
  (`%LOCALAPPDATA%\app.voiceflow.local` on Windows). Recordings are deleted after 14 days; turn them off in Settings
  if you don't want them at all.
- Errors and crashes are written to a small log, `voiceflow.log`, in the same folder, so that a problem can be
  reported: the time, the versions of VoiceFlow and of your system, and what failed. Never what you said or wrote, your
  dictionary or snippets, or the names of your apps, windows or files. It is kept to 256 KB, with one older file, and
  never sent anywhere. "Show log" in Settings, under Privacy, opens its folder.
- If the history or settings file is found damaged at startup, VoiceFlow says so, keeps the old file under another name
  (with "damaged" in it, as are its recordings) and starts a new one. Delete those copies yourself: they don't expire,
  and "Delete all" leaves them.
- Text typed while you speak does not touch the clipboard. Text inserted when you finish is pasted through it. On
  Windows it is kept out of clipboard sync, but it can still appear in your local clipboard history (Win+V). On a Mac, Universal Clipboard may share it with your other Apple devices.

## Credits and licences

VoiceFlow is free to use, change and share under the [Apache License 2.0](LICENSE). Copyright 2026 the VoiceFlow
authors. It is built on:

- [tinyasr](https://github.com/dkaraush/tinyasr) does the speech recognition. The code and models are under the
  Apache License 2.0; a copy is in [`vendor/tinyasr/LICENSE`](vendor/tinyasr/LICENSE). Its authors state that the
  models were trained primarily on [YODAS v3](https://huggingface.co/datasets/espnet/yodas3) (ESPnet,
  [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/)), a corpus of Creative Commons-licensed YouTube audio;
  see the dataset card for per-source attribution.
- Auto-detect uses tinylid, the language detector that is part of tinyasr (Apache License 2.0, the same copy of the
  licence). It is a small Whisper-tiny style encoder ([Whisper](https://github.com/openai/whisper) is by OpenAI, MIT
  License).
- [Silero VAD](https://github.com/snakers4/silero-vad) finds the speech in a recording. MIT License.
- English Plus is [Cohere Transcribe 2 Nano](https://huggingface.co/CohereLabs/cohere-transcribe-2.0-nano) by Cohere
  (Apache License 2.0), in [handy-computer's GGUF file](https://huggingface.co/handy-computer/cohere-transcribe-2.0-nano-gguf).
- [transcribe.cpp](https://github.com/handy-computer/transcribe.cpp) runs it, on [ggml](https://github.com/ggml-org/ggml).
  Both MIT License.
