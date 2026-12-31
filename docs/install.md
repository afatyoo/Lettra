# Installing Lettra

Lettra is free and open source. The installers are not signed with a paid Apple or Microsoft certificate yet, so macOS and Windows show a warning the first time. This page shows how to get past it safely.

Download the latest version from the [releases page](https://github.com/afatyoo/Lettra/releases). Only download Lettra from this repository or from lettra.afatyo.web.id.

## macOS

1. Open the `.dmg` and drag **Lettra** to **Applications**.
2. Open Lettra from Applications. macOS says it cannot verify the developer. Click **Done** (or **Cancel**).
3. Open **System Settings > Privacy & Security** and scroll down to **Security**. You will see a line about Lettra being blocked. Click **Open Anyway**, then confirm with your password or Touch ID.
4. Lettra opens. From now on it opens normally, and later versions arrive through the built-in updater.
5. macOS asks whether Lettra may send notifications. Answer before you quit Lettra, because macOS treats no answer as a refusal. You can change it later in **System Settings > Notifications**.

On macOS 14 or older you can instead right-click Lettra in Applications, choose **Open**, then **Open** again.

**Using Terminal instead.** If you prefer, this removes the download warning for Lettra only:

```bash
xattr -dr com.apple.quarantine /Applications/lettra.app
```

## Windows

1. Run `lettra_..._x64-setup.exe`.
2. If **Windows protected your PC** appears, click **More info**, then **Run anyway**.
3. Follow the installer. Later versions arrive through the built-in updater.

## Linux

Lettra needs WebKitGTK 4.1, which Ubuntu 22.04, Debian 12, Fedora 38 and newer releases have. The packages are for 64-bit Intel and AMD computers (x86_64).

The easiest way is the [package repository](https://packages.lettra.afatyo.web.id): add it once, and new versions arrive with your system updates. Or pick one file:

* **Debian, Ubuntu, Mint:** `sudo apt install ./lettra_..._amd64.deb`
* **Fedora, openSUSE:** `sudo dnf install ./lettra-...x86_64.rpm`, or `sudo zypper install ./lettra-...x86_64.rpm`
* **Other distributions:** make the `.AppImage` executable (`chmod +x`), then run it.

Passwords and sign-in tokens are kept in the Secret Service, so GNOME Keyring or KWallet has to be installed and unlocked. On GNOME, the tray icon needs the AppIndicator extension. Without it Lettra still works: open it again from the app menu to bring a hidden window back.

To open `mailto:` links with Lettra: `xdg-mime default lettra.desktop x-scheme-handler/mailto`.

## Why the warning appears

Removing the warning needs an Apple Developer ID (paid yearly) and a Windows code signing certificate. Lettra does not have them yet. Every update package is still signed with Lettra's own key, and the app checks that signature before it installs an update.

## Updating

Open **Settings > About > Check for updates**, or wait for the update banner. Versions 0.1.0-beta.1 and beta.2 have no updater and need one manual download.

To try new features early, turn on **Get beta versions** on the same page. Beta versions can still have problems. If you turn it off again, the installed version stays until a newer stable version is out. The package repository has stable versions only.

On Linux, the `.deb` and `.rpm` packages ask for an administrator password when an update is installed. The `.AppImage` replaces its own file, so keep it in a folder you can write to. If you added the package repository, updates come from apt, dnf or zypper instead.
