# Send feedback: a marked-up picture and a note

*Status: built 2026-12-23 (w-93ab).*

## 1. What it does

**Help › Send Feedback** takes a picture of the Cobalt window and opens it with a note under it.

- **Draw**, **Box**, and **Redact** mark the picture; **Undo** takes the last mark back.
- **Copy picture** and **Save picture** give a PNG with the marks drawn into it. A redaction is
  solid black and drawn last, so nothing under it is left in the file.
- **Copy note** gives the note, then a line with the Cobalt version, the operating system, the
  theme, and the scale. The window shows that line.
- **Closing the window keeps the draft** until Cobalt closes. **Retake** starts a new picture and
  keeps the note.
- The picture shows whatever the window shows, including data and server names. The window says so.

Cobalt sends nothing itself. The switch is **Settings › Advanced › Features › Send feedback**.

## 2. How the picture is taken

On Windows, `PrintWindow` draws the window's own content, so a window in front doesn't matter. It
gives nothing while the screen is locked; Cobalt then says that it couldn't take one. GPUI can only
draw its window to a picture in its test build, so on Linux and macOS you take the picture with the
system's tool and choose **Open picture**.

`scripts/gpui-feedback.sh` checks the rest with a made-up picture.

## 3. Where it goes

**Open GitHub issue** (chosen by the founder, 2026-12-23) copies the picture, and opens a new issue
on `methodify/cobalt-sqlworks` in the browser. The note fills in the text, and its first line is the
title. A link can't attach a picture, so the user pastes it and submits. Nothing is public until they
do, and the window says that issues are public.

Windows passes about 2,080 characters to a browser. A longer note is cut to fit, the issue says so,
and the notification offers **Copy note** for the rest.
