# Translating Sağanak

Each language is one file, `i18n/<code>.po`, for the desktop app, the Android app and the browser extension together.
You need no programming tools to work on it.

## Improving a language

1. Open its file with [Poedit](https://poedit.net) or any text editor, or with the pencil on its GitHub page.
2. Change the text after `msgstr`. The text after `msgid` is the English one and stays as it is.
3. Send a pull request, or open an issue and attach the file.

A text marked `# machine` was written by a machine. When you have read it and it is right, or you have corrected it,
delete that line: the text is then yours, and no machine changes it again.

A text marked `#, fuzzy` had its English changed since it was translated. Correct it and delete the word `fuzzy`.

If you want to be named in the app, add a line at the top of the file: `# Your Name, 2027.`

## Seeing your texts in the app

The desktop app reads translations from its data folder too, over the ones it comes with:

1. Put your file into a folder `translations` in the data folder: `%APPDATA%\Saganak\translations` on Windows,
   `~/.local/share/saganak/translations` on Linux, `~/Library/Application Support/Saganak/translations` on macOS.
2. Restart Sağanak and choose the language in the settings under General. A language of your own shows however little of
   it is done.
3. After a change, press "Reload translations" in that list. "Mark untranslated texts" puts what is missing in [brackets].

A line the app can't read is named in the log.

## Starting a language

The languages the app knows are in `i18n/languages.tsv`. With [Node](https://nodejs.org) 22 or newer:

    node scripts/i18n.mjs start <code>

Without Node, open an issue and ask for the file.

## Rules

- Keep placeholders such as `{}`, `{0}`, `{n}`, `%1$s`, `$1` and `{ $a1 }`. They stand for a number, a name or a size.
  Their order may change; for two `{}` in one text the English already numbers them.
- Texts with a number have as many forms as the language needs (`msgstr[0]`, `msgstr[1]`, …). A form may leave the
  number out only when it is for a single number, as "one file" is.
- Keep spaces and line breaks at the start and end of a text.
- Buttons and menu entries have little room; prefer the short word.
- Take no texts from other apps' translations.
- The names of countries aren't in the file; they come from [Unicode CLDR](https://cldr.unicode.org).
- The setup for Windows has one message that isn't in the file either: it is in English and Turkish in
  `crates/saganak-starter`.

`node scripts/i18n.mjs check` finds broken placeholders and missing forms, and the pull request runs it too.
`node scripts/i18n.mjs stats` shows how much is translated. After a change `node scripts/i18n.mjs update` writes the
files the Android app and the extension use; a pull request may leave that step to us.

A language is offered in the app from 20% on, is chosen by itself from 80% on, and counts as complete from 95% on when
no text in it is marked `# machine`.

Translations are contributed under the project's license, [CC BY-NC-SA 4.0](LICENSE).
