# Updating from inside the app

Asked by Omar on 2026-12-22: the update check should offer to download the
new version itself, "without needing to install a new installer".

## What it does

1. The check runs as before (each time the app opens, unless switched off).
2. When a newer version is out, Home offers **Update** next to **See
   what's new**. Nothing is downloaded before that press.
3. **Update** downloads the release's file for this system in the
   background, with its progress and **Cancel**. It is kept only if its
   size and SHA-256 are the ones GitHub lists.
4. **Install now** asks about files with unsaved changes, then:
   - **Windows:** the app closes; a copy of it waits for that, checks the
     file's SHA-256 once more, runs Windows Installer (progress window
     only) and opens the new version.
   - **Android:** the system's package installer replaces the app.

`hc update`, `hc update download` and `hc update install` do the same.

## What it cannot skip

- **Windows** asks once per update to allow the change, because Hypercube
  is installed for every user of the computer. The question names an
  unknown publisher until the installer is signed.
- **Android** asks before replacing the app. From Android 12 it may stop
  asking once the app has updated itself.
- **Android** accepts only an update signed with the same key as the
  installed app. Versions 0.1.0, 0.2.0 and 0.3.0 were each signed with a
  different throwaway key, so none can update another. Releases need the
  lasting key described in the README, and the first version signed with it
  has to be installed by hand after removing the old one. Removing it
  deletes every file saved inside it: say so, and how to share them out
  first, wherever people are told to remove it (README, release notes).
- Versions up to 0.3.0 do not have this feature, so the first version that
  does is installed by hand on every system.

## Not covered

- A folder unpacked from the .zip is not replaced; Home links to the page.
- The Mac preview has no update check yet.
- The checksum comes from GitHub like the file does: it catches a damaged
  download, not a release changed by someone with access to the repository.
