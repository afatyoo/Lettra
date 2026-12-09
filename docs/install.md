# Installing Lettra

Lettra is free and open source. The installers are not signed with a paid Apple or Microsoft certificate yet, so macOS and Windows show a warning the first time. This page shows how to get past it safely.

Download the latest version from the [releases page](https://github.com/afatyoo/Lettra/releases). Only download Lettra from this repository or from lettra.afatyo.web.id.

## macOS

1. Open the `.dmg` and drag **Lettra** to **Applications**.
2. Open Lettra from Applications. macOS says it cannot verify the developer. Click **Done** (or **Cancel**).
3. Open **System Settings > Privacy & Security** and scroll down to **Security**. You will see a line about Lettra being blocked. Click **Open Anyway**, then confirm with your password or Touch ID.
4. Lettra opens. From now on it opens normally, and later versions arrive through the built-in updater.

On macOS 14 or older you can instead right-click Lettra in Applications, choose **Open**, then **Open** again.

**Using Terminal instead.** If you prefer, this removes the download warning for Lettra only:

```bash
xattr -dr com.apple.quarantine /Applications/lettra.app
```

## Windows

1. Run `lettra_..._x64-setup.exe`.
2. If **Windows protected your PC** appears, click **More info**, then **Run anyway**.
3. Follow the installer. Later versions arrive through the built-in updater.

## Why the warning appears

Removing the warning needs an Apple Developer ID (paid yearly) and a Windows code signing certificate. Lettra does not have them yet. Every update package is still signed with Lettra's own key, and the app checks that signature before it installs an update.

## Updating

From beta.3 on, open **Settings > About > Check for updates**, or wait for the update banner. Older betas need one manual download.
