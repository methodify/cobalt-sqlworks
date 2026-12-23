# Send feedback: a marked-up picture and a note

*Status: built 2026-12-23 (w-93ab), except where the feedback goes (section 3).*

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

Cobalt sends nothing. The switch is **Settings › Advanced › Features › Send feedback**.

## 2. How the picture is taken

On Windows, `PrintWindow` draws the window's own content, so a window in front doesn't matter. It
gives nothing while the screen is locked; Cobalt then says that it couldn't take one. GPUI can only
draw its window to a picture in its test build, so on Linux and macOS you take the picture with the
system's tool and choose **Open picture**.

`scripts/gpui-feedback.sh` checks the rest with a made-up picture.

## 3. Decision: where it goes

`methodify/cobalt-sqlworks` on GitHub is public and accepts issues. A link can fill in an issue's
title and text, but it can't attach a picture.

1. **An Open GitHub issue button** (recommended). It copies the picture, and opens a new issue in
   your browser with the note filled in. You paste the picture and submit. Nothing is public until
   you do. It needs a GitHub account, and the window would say that issues are public.
2. **An email button**, to an address you choose. It works without a GitHub account, and you attach
   the picture yourself. The address would be public.
3. **Neither.** People copy the picture and the note, and send them the way they talk to you now.
