# Translations

*Status: proposed 2026-12-24 (w-4c5d). Nothing is built. Section 4 lists what needs a decision.*

## 1. Size

A rough count on 2026-12-24 (string literals that read like UI text, without tests, logs, or SQL):

| Where | Strings | Words |
|---|---|---|
| The app's windows (`cobalt-gpui`) | about 1,560 | 9,900 |
| Commands, messages, and errors (`cobalt-workbench`) | about 780 | 3,900 |
| Plan findings and operators (`cobalt-plan`) | about 270 | 900 |
| Other crates (engine names, sign-in, dacpac object types) | about 570 | 1,700 |

That is about 3,000 strings and 16,000 words, in about 135 files. Some don't need translating, such as
plan operators and object types, which are the names SQL Server uses. About 420 have values
in them ("{n} rows"), and need plural forms and a word order that can change.

## 2. How it would work

- Each string gets a key in a message file, one file for each language. English is built in, and a
  missing translation shows the English text.
- **Settings > Appearance > Language** offers **Same as Windows** and each language that ships. It
  applies at once.
- `rust-i18n` is in the build already, because the component library uses it for its own texts. It has
  no plural rules of its own. Fluent has them, and suits the 420 strings with values better.
- A check in CI fails when a key is missing from English, or a translation uses a value that isn't
  there.
- Dates and numbers in results keep following their own settings, not the language. SQL, server
  errors, column names, and exported files are never translated.
- Text gets longer: German is often a third longer than English. Toolbars already drop labels when
  they don't fit; dialogs with fixed widths need a look in each language.

## 3. Accessible labels

The item says that accessible labels stay in English, because the check scripts find controls by them.
That would make a screen reader read English names in a translated app. It also isn't enough: many
buttons have no label of their own, and take their name from the text you see.

Proposed instead: translate accessible labels with everything else, and run the check scripts in
English, always. A test copy starts in English whatever Windows says. The scripts then stay as they
are.

## 4. Decisions

1. **Which language first?** It depends on who uses Cobalt and who can review.
2. **Who reviews it?** It needs a fluent speaker who works with SQL Server. A machine translation that
   nobody reviewed doesn't meet the item's "Done when".
3. **When?** Recommended: after Kusto. Every new feature adds text, and moving the strings touches
   almost every UI file. The alternative is to move the strings now, and add new text through the
   message file from then on.
4. **Are translated accessible labels all right?** Recommended: yes, as in section 3.

Without a reviewer, the recommendation is to defer this.
