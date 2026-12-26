title: Install Cobalt
short: Install
tile: install
summary: Download Cobalt for Windows, Linux, or macOS, check the download, and keep it up to date.

---

Cobalt is free. You don't need an account, and the installer needs no administrator rights on Windows. To get the latest version, go to the [download section of the homepage](/#download).

## Windows

You need 64-bit Windows 10 or 11.

1. Download the file that ends in `x64-setup.exe`, and run it.
2. If Windows SmartScreen shows a warning, choose **More info**, then **Run anyway**. The installer isn't signed with a commercial certificate. You can [check the download](#check-the-download) first.

Cobalt installs for your user account only. It opens `.sql`, `.sqlplan`, and `.ipynb` files if you choose it as the program for them.

If you can't run installers, download the `.zip` file, unpack it, and start `cobalt-windows-x86_64.exe`.

## Linux

You need a 64-bit Intel or AMD computer.

- **Debian 12, Ubuntu 22.04, and later:** download the `.deb` file and install it with `sudo apt install ./cobalt_*_amd64.deb`.
- **Other distributions:** download the `.AppImage` file, make it executable with `chmod +x`, and start it.
- **Without installing:** unpack the `.tar.gz` file and start the program in it.

Cobalt keeps passwords in the desktop's keyring, through the Secret Service that GNOME Keyring and KWallet provide.

## macOS

You need a Mac with Apple silicon.

1. Download the `.dmg` file, open it, and drag Cobalt to **Applications**.
2. The app isn't notarized by Apple, so the first time, right-click it and choose **Open**. If macOS still refuses, go to **System Settings > Privacy & Security** and choose **Open Anyway**.

Cobalt gets most of its use on Windows. If something looks wrong on your Mac, [report it](https://github.com/methodify/cobalt-sqlworks/issues).

## Check the download

Every release has a file named `SHA256SUMS`. Compare its line for your download with what your computer computes:

```powershell
Get-FileHash .\cobalt_*_x64-setup.exe
```

```bash
sha256sum --check --ignore-missing SHA256SUMS
```

The files also carry a signed record of the GitHub workflow that built them. If you have the [GitHub CLI](https://cli.github.com/), you can check that record:

```bash
gh attestation verify <file> --repo methodify/cobalt-sqlworks
```

## Update

When Cobalt starts, it asks GitHub whether there is a newer version. If there is one, you can install it now, install it when you close Cobalt, or skip it. Cobalt checks the installer against `SHA256SUMS` before it runs it. Your connections, settings, and open tabs stay.

To check yourself, choose **Help > Check for Updates**. To turn off the check at start, clear **Check for updates at start-up** in **Settings > Advanced**.

To read what changed, choose **Help > What's New (Changelog)**.

## Uninstall

Remove Cobalt the way you remove other programs on your system. Your connections, history, and settings stay in [Cobalt's folders](privacy#where-cobalt-keeps-things), so a later installation finds them. To remove everything, delete those folders too.
