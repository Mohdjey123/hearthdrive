# HearthDrive user guide

How each part of HearthDrive works, in more detail than the [README](../README.md).

## Connecting your computers

Nothing extra to install: each HearthDrive node connects to other nodes by itself.

1. Open **Devices** in HearthDrive on the first computer and choose **Add device**. **Connections** should say **Reachable from anywhere**.
2. On the second computer, choose **Join a cloud** (or **Join an existing cloud** during setup) and paste the link.
3. Back on the first computer, check that the fingerprint matches the one shown on the second, and approve.

Both computers can then browse each other from **Files** → device menu, from any network. Each keeps its own files and database. Each device card shows whether the connection is **Direct** or **Relayed**.

**Your other devices pair by themselves.** Pair each new device with one computer (your main node) and that computer introduces it to every other device it is paired with, and them to it, within about a minute. An introduced device is marked **Introduced by …** and is trusted no further than the device that introduced it: its role there is the lesser of the two, it sees only the storage the introducer sees, and it never introduces others in turn. Unpairing a device on the main node removes it from the others too; a device you remove by hand is not added again. Turn this off with **Devices** → **Pair my devices with each other** (this also removes the devices it added).

How it works: every connection is QUIC with TLS 1.3, authenticated with the two devices' own keys. Devices first try to connect directly. On the same network that always works; across the internet it usually works through NAT hole punching. When it doesn't (some corporate, hotel or mobile networks), traffic goes through a relay server. A relay only forwards encrypted packets and cannot read them. The free public relays are rate-limited, so large transfers over a relay are slow. If you often hit that, run your own [`iroh-relay`](https://docs.iroh.computer/relays) on a small server and start HearthDrive with `NEXUS_RELAY=https://relay.example.com`. The first time HearthDrive runs, Windows may ask whether to allow `nexus-service` through the firewall. Allow it on private networks; it only accepts connections from paired devices and pairing requests that carry a valid code.

## Working across devices

* **No waiting for a paired device.** Storage, folders and the device list of paired devices are remembered on screen, also after restarting the app, and refreshed in the background, so switching tabs shows them at once. They are forgotten when you sign out.
* **See it all on the globe.** **Globe** shows this computer and every device paired with it on a 3D Earth, with a line of light to each one that is connected. While files move, light runs along the line the way they go, with the speed beside it. Drag to turn it, scroll to zoom, and click a device for its connection, delay, speed over the last minute and running transfers. Devices tell the ones they are paired with their time zone, and are shown near its main city; nothing is looked up on the internet. To put one where it really is, click it and choose **Change** next to **Place** (kept on this computer only). Devices in one place share one light, with no line between them.
* **Search everywhere.** In **Files**, type a search and tick **All devices** to search this computer and every paired device that is online. Results say which device each file is on.
* **Copy between devices.** Select one or more files and choose **Copy to another device**. Pick the device, storage and folder. Folders are copied with everything inside them. The copy runs in the background (see **Transfers**); the content streams from the source to the destination through your node, nothing is stored in between, and a dropped connection continues from where it stopped.
* **Control transfers.** On **Transfers**, pause a copy, sync or backup and resume it later (each file continues from where it stopped), choose **Run next** to put a waiting one first, and **Retry what failed** to send only the files a copy could not. **Settings** there sets how many transfers run at once, a speed limit shared by all of them, and hours to transfer in (for example 22:00–07:00; outside them transfers wait and running ones pause). A copied file is checked against the original's BLAKE3 hash when the original has been hashed, sent once more if they differ, and counted as **checked**.
* **Limit what a device sees.** On **Devices**, each paired device shows **Storage it can see here**. Choose all storage or specific locations. Everything else is invisible to that device: it cannot list, search, download or upload there.
* **People.** Under **Settings** → **People**, an owner or administrator can add accounts (administrator, editor or viewer), change roles, lock accounts and remove people. People sign in from a browser on the computer itself (see [Signing in safely](#signing-in-safely)). The only owner cannot be removed or demoted.
* **Limit what a person sees.** Next to each editor or viewer, the storage button opens **What … can use**: all storage, or chosen locations on this computer and on your paired devices. Everything else is invisible to them, on every device, including in search, sync, transfers and the activity log. Owners and administrators always see everything. A change applies to their very next request.
* **Start with Windows.** **Settings** → **Start with Windows** starts HearthDrive in the system tray when you sign in, which also starts the storage service (a per-user start-up entry; no administrator rights). The tray menu shows what HearthDrive is doing and opens the HearthDrive folder, Transfers and Settings.

## History

**History** (**All devices** next to the activity on **Overview**, or tick it under **More pages**) shows what happened on this computer and every paired device in one list: files added, changed and deleted, shares and comments, sign-ins, devices, backups and settings, with who did it and where.

* **Find something.** Search by a name, a file or what happened, and narrow it by kind, device and dates.
* **Keep it.** **Save as CSV** makes a file for a spreadsheet, **JSON** one for programs, of everything the search finds (up to the newest 100,000 entries).
* **What you see.** Owners and administrators see everything on their own computer. From a paired device you see as much as its role there allows: everything as an administrator, otherwise files and sharing without sign-ins and accounts. People limited to some storage see only what they did themselves. The page says which devices show only a part, are offline, or need HearthDrive 1.2.

## Your menu

The menu starts short: Overview, Globe, Files, Photos, Devices and Settings (on a phone also Backup). Choose **More pages** at its end, or **Settings** → **Choose pages**, and tick what you use. Each device and browser keeps its own choice.

* **Pages show up when you need them.** A page with something set up on it (a sync, a backup, a share link, a rule, a plugin) comes into the menu by itself, unless you took it out. **Transfers** shows while something is being copied.
* **Taking a page out only hides it.** Its syncs, backups and links carry on, and buttons elsewhere in HearthDrive still open it.

## Sync and versions

* **Sync a folder.** Open **Sync** → **New sync**, choose a folder here and a folder on a paired computer, and a direction: both ways, only to the device, or only from the device. Sync runs within about 20 seconds of a change here, every five minutes otherwise, and whenever you press **Sync now**.
* **Nothing is deleted outright.** A file removed on one side goes to the trash on the other. If a file changed on both sides, the newer one keeps its name and the other is kept beside it as `name (Device's copy date).ext`.
* **Safety stop.** If most of a folder disappears at once (an unplugged drive, a moved folder), sync does not remove the files on the other side. It says so on the Sync page; press **Sync now** if the removal was meant.
* **Earlier versions.** When sync, a copy or an upload with "replace" overwrites a file, the old content is kept (the last ten per file). Open **Properties** on a file to download or restore one. Restoring keeps the current content as a version too.
* **Fast transfers.** Large files are sent in several pieces at once, small files many at a time, and of a changed large file only the parts that changed. All devices need this version for the full speed; older ones still work as before.
* **Resumable uploads.** Files over 8 MB are uploaded in pieces. If the connection drops, the upload continues where it stopped; choosing **Retry** (even after closing the app) picks up from there.

## Backups

Sync keeps folders the same; a backup keeps their **history**, so you can bring back what a folder held yesterday or last month, also after deleting or changing it on every device.

* **Set one up.** Open **Backups** → **New backup**, choose a folder here, a paired computer and a place on it, how often (every hour to every week) and which snapshots to keep: the latest few, and the newest of each of the last days, weeks and months (by default 7 latest, 14 daily, 8 weekly, 12 monthly).
* **What is stored.** On the other computer the backup gets a folder of its own (`<this computer> - <folder>`) holding each distinct file content once (`objects/ab/ab12…`), and one small file per snapshot listing every file's path, size, date and hash (`snapshots/<date>_<id>.nxb`). A file that did not change, or exists twice, is not sent or stored again. Snapshots that fall out of the keep rules are forgotten, and contents no kept snapshot uses go to that computer's trash.
* **Checked.** After every backup a sample of the stored contents is read back and compared with their hashes; **Check** (the shield) reads back everything. A damaged or missing content is sent again from this computer when it still has it, and the result shows on the backup.
* **Restore.** **Snapshots** lists every kept snapshot. Browse one, tick files or folders (or none for everything) and restore them **beside** the original (a new folder named `… (restored <date>)`) or **over** it (files that differ are replaced, each keeping its current content as a version). Every restored file is checked against its hash.
* **Encrypted.** New backups are encrypted (you can turn it off when setting one up). Every content and snapshot list is encrypted with ChaCha20-Poly1305 in 64 KiB chunks, so damage, reordering or a cut-off file is noticed, and contents are stored under keyed names that do not reveal their hashes. The backup's 256-bit key is kept on this computer protected for your Windows account (DPAPI). Unencrypted backups store contents under their plain BLAKE3 and snapshot lists as `.json`.
* **Recovery key.** When an encrypted backup is set up, HearthDrive shows its recovery key once (14 groups of four letters and digits, with a checksum against typing mistakes). Keep it away from this computer. The key icon on the backup shows it again after you enter your password.
* **Open a backup from another computer.** If the computer that made a backup is lost or set up again, open **Backups** → **Open a backup** on any computer paired with the device holding it: choose the device, the backup's folder there, a folder here to restore into, and enter the recovery key. Its snapshots appear, ready to browse and restore; it starts paused, and resuming it continues the backup from this computer into the same place.

## Extra copies

Sync keeps two folders the same both ways, and a backup keeps history in its own format. An **extra copy** is the simple middle: an ordinary folder on another computer that always holds what the folder here holds, so a failed drive or a stolen laptop does not take your files with it.

* **Keep a copy.** Open **Copies** → **Keep a copy**, choose a folder here, a paired computer and a place on it. HearthDrive checks there is room, copies everything over, and from then on copies new and changed files within a minute (every five minutes while nothing changes). **Add another** keeps a further copy on another computer; the page shows how many up-to-date copies each folder has.
* **Removed files are kept.** A file removed here is not removed from the copy straight away: it stays there for 30 days (7 days to a year, or not at all), listed under **… removed here are kept**, where you can **Bring back** any of it. After that it goes to that computer's trash. So a mistake here never wipes the copy too.
* **The copy follows this computer.** A file changed on the other computer is replaced by the one here (its content there kept as a version). Files that only exist on the other computer are left alone.
* **Checked.** Every copied file is checked against its BLAKE3 hash. Once a week part of the copy is read back and compared with the files here; **Check** reads all of it. A copy that no longer matches is sent again.
* **Not a backup.** A copy holds only the current files. For earlier versions of files, also set up a backup.

## Drive health

**Drive health** shows, for this computer and each paired one:

* **Disks.** Windows' own verdict for every physical disk (healthy, warning, failing), read every half hour, with temperature, wear, power-on hours and uncorrected errors. Without administrator rights HearthDrive asks the disks themselves (the NVMe health log, the drive's temperature and its own failure prediction), so most of this shows either way.
* **Free space.** A drive is *nearly full* under 10% free and *almost full* under 3% or 1 GB.
* **Missing storage.** Each storage location is looked at every minute. One that disappears (a drive unplugged or failing) is shown until it is back, and both events go into the activity log.
* **Silent damage.** Once a month (or when you press **Verify files**) HearthDrive reads every file of a storage location and compares it with the hash taken when it was indexed. A file whose content changed while its size and date did not was damaged on the disk. It is listed with where a good copy is (an extra copy or a backup); **Repair** puts the right content back and keeps what was there as a version. If a program changed the file on purpose without changing its date, **It is fine** accepts its current content.
* **Report.** **Copy report** puts a plain-text summary of all of it on the clipboard.

Problems also show at the top of **Overview**.

## Signing in safely

People sign in to a computer's HearthDrive from a browser on that computer (the app itself signs in by itself). **Settings** → **Security** has:

* **Two-step sign-in.** **Turn on**, enter your password, scan the QR code with an authenticator app (Microsoft Authenticator, Google Authenticator, 2FAS, Aegis and others) and type the code it shows. From then on, signing in asks for a six-digit code after the password. Each code works once. You also get ten **recovery codes**, shown once: keep them away from this computer, and use one when your phone is not at hand. **New recovery codes** replaces them.
* **Passkeys.** **Add a passkey** to sign in with Windows Hello (face, fingerprint or PIN), your phone or a security key instead of a password and code. Passkeys are made for `localhost`, so open the web interface at `http://localhost:47100` rather than `http://127.0.0.1:47100` (the sign-in page links to it). On the sign-in page, **Sign in with a passkey**.
* **Where you are signed in.** Every browser session with its browser, how it signed in and when it was last used. **Sign out** ends one; **Sign out everywhere else** ends all but this one.
* **Confirming it is you.** Turning two-step sign-in off, making new recovery codes, adding a passkey and showing a backup's recovery key ask for your password again, and a code when two-step sign-in is on.
* **Security log.** Sign-ins (with how), refused sign-ins (wrong password or code, a locked account, an unknown passkey), and changes to accounts and devices. Owners and administrators see everyone's; others see their own. **History of all devices** opens the same for every device; see [History](#history).

Owners and administrators can also, under **Settings** → **People**:

* **Lock** an account: the person is signed out everywhere and cannot sign in, with a password or a passkey, until it is unlocked. The last owner who can sign in cannot be locked.
* **Turn off two-step** for someone who lost their phone and their recovery codes; they then sign in with their password and can set it up again.
* **Require two-step sign-in** of everyone who signs in here. Turn it on for yourself first. Anyone who has not set it up is signed out and does so at their next sign-in, before they get in; nobody can turn it off for themselves while it is required. It is about passwords: signing in with a passkey, the HearthDrive app on this computer, paired devices and tokens for programs work as before. Each computer has its own setting.

And on **Devices**, **Block** a paired device that was lost or stolen: its requests are refused at once, and this computer stops syncing, copying and backing up to it. It stays paired, so **Unblock** needs no new pairing.

## Phone backup and the share menu

* **Back up photos and videos.** In the phone app, open **Backup**, choose what to back up (camera and screenshots, pictures, videos), a paired computer and a folder on it, and allow HearthDrive to read your photos when Android asks. Photos keep their folders and dates (for example `DCIM/Camera/IMG_1234.jpg`).
* **When it runs.** While HearthDrive is open on the phone: when you open it, every 15 minutes, and when you press **Back up now**. Only new and changed files are sent; a photo edited on the phone replaces its copy, and the computer keeps the earlier one as a version.
* **Nothing is removed.** Deleting a photo on the phone keeps the copy on the computer. Deleting the copy on the computer does not make the phone send it again. Files already on the computer with the same name and size (after reinstalling the app, say) are not sent twice.
* **Share to HearthDrive.** In any app, choose **Share** → **HearthDrive** for files, photos or text. HearthDrive asks which computer and folder to send them to; the transfer appears under **Transfers**. **Later** keeps them in the app until you send or discard them.

## Shared folders and comments

* **Share a folder.** An owner or administrator selects a folder in **Files** and chooses **Share with people** (the people icon), then picks people on this computer or paired devices and what each may do: **Can view** (open and download), **Can edit** (add, change and delete inside it) or **Add files only**. **Sharing** lists every shared folder with its members; **Edit** changes them or stops sharing. The files themselves never move.
* **What sharing adds.** A shared folder adds to the storage locations someone may see; it never takes anything away and never goes beyond their role: a viewer given **Can edit** still only views, and owners, administrators and anyone not limited to some storage see everything already (the dialog says so). To give someone only a few folders, limit them to no storage under **Settings** → **People**, then share the folders with them.
* **Shared with you.** Folders shared with you appear next to the storage locations in **Files** (with a people icon) and under **Sharing**. Inside one, the path starts at the shared folder, and the badge says what you may do. Members can't rename, move or delete the shared folder itself; search, recent files, trash and live updates include what is inside it.
* **Drop folders.** **Add files only** turns a folder into a drop box: members upload files and make folders but see nothing that is in it, and nothing is replaced; a file with a name already there is saved as "name (1)". Their role must allow adding files (editor or contributor).
* **Devices.** A folder shared with a paired device is open to the people using it, as far as their own limits on their computer allow.
* **When it follows the folder.** Renaming or moving a shared folder (or a folder above it) in HearthDrive keeps it shared. If it is renamed or moved in Explorer, **Sharing** marks it **Folder not found**; share it again under its new name.
* **Groups and family spaces.** On **Sharing**, **New group** puts people on this computer together (your family, say); a folder shared with the group is shared with everyone in it, and with people added to it later. Someone removed from the group loses its folders at once. **New family space** makes a folder and shares it with a group (or a new group of the people you tick) in one step. Someone given a folder both directly and through a group gets whichever allows more.
* **Upload links.** To collect files from people who have no HearthDrive, select a folder in **Files** and choose **Ask for files** (the inbox icon). Give the link a title, a message, how long it works and how much it may take in all. Whoever opens it gets a simple page to drop files on: they see nothing already in the folder, and a file with a name that is there already is saved as "name (1)". Files are added as you, so a link never does more than you may, and stops working if you lose access. **Sharing** lists your links (everyone's, for owners and administrators) with what they received; the bin takes one down at once.
* **Where upload links work.** HearthDrive has no server on the internet, so the page is served on the address for programs (**Settings** → **Programs, WebDAV and S3**): on the local network when that is allowed (guests on your Wi-Fi), otherwise only on this computer. The dialog says which, and owners and administrators can open it to the local network from there. To send files to someone further away, use a share link (below).
* **Comments.** The **Properties** panel of a file or folder has comments for everyone who can open it, including viewers (Ctrl+Enter posts). Authors delete their own comments; owners and administrators can delete any. Comments stay with the file through renames, moves and the trash, and go when it is deleted for good. They work on paired devices' files too. Next to a video that is playing, a comment is about the moment you began to write it; choose its time to go there.
* **Private comments.** Under a comment you are writing, **Who sees it** → **Only people I choose** lists the people, groups and paired devices that can open the file. Only you and those you tick see the comment; everyone else, owners and administrators included, is not told there is one. With nobody ticked it is a note to yourself. A comment for a paired device is seen by the people using that device. Private comments never go through a review link. They are hidden by HearthDrive, not encrypted: someone who can open HearthDrive's data folder on that computer could read them. The other device needs HearthDrive 1.2 for private comments on its files.

## Share links

* **Make a link.** In **Files**, select a file or folder and choose **Share a link**. Pick how long it works and how many downloads it allows, and optionally a password. The link appears in the dialog and under **Sharing**, ready to copy. A folder is shared as one zip file.
* **Links for review.** For a single file, choose **To review it**. Whoever opens the link watches the video, listens, or looks at the picture, PDF or text in their browser, and comments under a name they type, without an account. On a video or sound a comment belongs to the moment it was written at. Their comments appear with the file in HearthDrive marked **Guest**, and new ones raise a notification. **Sharing** counts them and opens the file.
  * Everyone with the link sees each other's comments and the ordinary ones people here write from now on. Tick **Show the comments already on this file** to include earlier ones. Private comments never show.
  * The original is offered only if you tick it. Without it, people get a version for viewing, but anyone who can watch something can also keep a copy of it.
  * Videos are converted while they play, to a size the connection can carry (about 240p over the free relays; your own relay carries more), which needs [ffmpeg](https://ffmpeg.org) on the computer that has the file. Without it the video plays as it is.
  * The page works in current Chrome, Edge and Firefox. If you host your own page, put the new `hearthdrive-link-page.zip` there first; older pages cannot open review links.
* **From this computer (the default).** Nothing is uploaded anywhere. The link opens a download page ([apps/link-page](../apps/link-page)) that runs iroh in the recipient's browser and connects to your computer by its key, through an encrypted relay that cannot read the file. The secret part of the link comes after `#`, which browsers never send to the page's server. The link works while the computer is on and remote access is allowed, for as long as you choose (or until you take it down), with no size limit. Browsers can only connect through a relay, and the free public relays hold each computer to 0.4 to 1 Mbit/s (3 to 7 MB a minute), so for large files Send is faster, unless you run your own relay. A password is kept only as an Argon2id hash.
* **Your own page for links.** The page only runs in the browser; files never pass through its host. To host your own copy, upload the files in `hearthdrive-link-page.zip` from a release to any HTTPS host (your own GitHub Pages works) and enter its address under **Sharing** → **Link settings**. Links made earlier keep the page they were made with.
* **Upload a copy with Send.** For when your computer will be off. The file is encrypted on the computer that holds it, with a new random key for every link. The key is the part of the link after `#`, which browsers never send to a server, so the Send service stores only data it cannot read. The recipient's browser decrypts it. A password is never stored by HearthDrive; it is turned into the key the service checks before a download.
* **Which Send service.** By default the public instance at send.vis.ee (files up to 2.5 GB). An owner or administrator can point HearthDrive at another Send instance, including one you host, under **Sharing** → **Link settings**.
* **Take a link down.** On **Sharing**, the bin stops a link from this computer at once, or deletes the file from Send. Links stop working by themselves when they expire or run out of downloads. The comments that came through a review link stay on the file.
* **On the phone.** Share files on your computers the same way; the computer holding the file serves it, or does the encrypting and uploading, and the phone offers its share sheet to send the link.
* **Who can share.** Owners, administrators and editors. Owners and administrators see every link made on a computer; everyone else sees their own. People limited to some storage can share only from it.

## Photos, music and films

* **Photos.** **Photos** shows every picture and video in your storage as a timeline by month, with the camera, a map of where photos were taken, **On this day** memories from earlier years, and photos that look alike (a perceptual hash, so resized or re-saved copies are found too). Camera raw files show their built-in preview. Albums collect photos from any storage location and can be shared with people on this computer. Dates and places come from the photos' EXIF data; nothing is uploaded anywhere.
* **Music and films.** **Media** lists music by artist and album (from the files' tags), films, series by season and episode (from their file names) and home videos, and plays them in the app. Each person's place in a video is remembered on every device, so a film started on the laptop continues on the phone. These features need `ffmpeg` installed and on the `PATH` of the computer that holds the videos; HearthDrive does not download it.
* **Quality that fits the connection.** On **Auto**, a video plays as it is when the browser can play it and the connection keeps up. Otherwise HearthDrive converts it while it plays, in several sizes (up to 1080p, or 4K when a graphics card does the work), and steps between them as the connection changes. You can jump to any place, and choose a quality yourself under the video. Videos the browser cannot play (MKV, HEVC, HDR from phones) work the same way. Converted parts are kept for up to 3 days, 6 GB at most.
* **Optimize videos.** Select a folder in **Files** and choose **Optimize videos** (the gauge icon) to get a small copy of every video in it, now and as new ones arrive, in 540p, 720p or 1080p. The copies are ordinary files in a folder named `Optimized` inside it, with the same folders, names, sound tracks and timecode, so you can edit with them (through the virtual drive, for example) and relink to the originals to export. They are also used for watching over slow connections. Videos that are small already are left out, nothing of yours is replaced, and the work waits while a laptop runs on battery. Turning it off keeps the copies made. Camera raw formats that ffmpeg cannot read (Blackmagic RAW, REDCODE) are not copied.

## Documents

* **Search inside documents.** HearthDrive reads the text of plain text and code files, PDFs, Word, Excel, PowerPoint and OpenDocument files, so search finds them by what they say. Scanned PDFs are read with Windows' own text recognition (the languages installed in Windows); reading text in pictures too can be turned on under **Settings** → **Documents** (it is slow on large photo collections).
* **Tags.** Documents get tags from what they say (*invoice*, *receipt*, *contract*, *payslip*…). Keep, remove or add tags in a file's **Properties**; **Files** can be filtered by tag, kind, size and date.
* **PDFs.** PDFs open in the app's own viewer, page by page, with zoom; search finds them by their text.
* **Documents page.** PDFs, Office files and photos of paperwork in one list, newest first, with a picture of the first page. HearthDrive reads each one's date, who sent it and the amount it is for from its text; correct any of them, and add a title or a note, in the document's details. Search goes through the text of every document; filter by type (*invoice*, *receipt*, *contract*, *utility*…), year and sender. The files themselves are never changed.
* **Scanning.** The Android app scans paper documents with Google's document scanner (it finds the page edges, straightens and cleans up the pages) into a PDF. The first scan asks which computer and folder to keep scans in; later scans go there by themselves, where they are read like any other document.
* **Sorting.** To file documents away by their tags, use a rule (below).

## Rules and suggestions

**Automation** has rules that look after a storage location by themselves. A rule says which files it is for (a folder and its subfolders, kinds, extensions, words in the name or the text, a tag, older than, larger or smaller than) and what to do:

* **Tag** them, **Move** them to a folder (with `{year}`, `{month}`, `{kind}` and `{ext}` in the name, using the date a photo was taken when known), **Copy** them to a paired computer (removing the originals once the copy is checked, if you choose), or send them to the **Trash** (only with at least one condition).
* A rule runs when files arrive, every hour or every day, or when you press **Run now**; **Preview** lists what it would do first. Each file is handled once per rule, so moving a file back is not undone again.
* **Suggestions** at the top of the page point out storage that is nearly full (with where there is room on this computer or a paired one), duplicates worth removing and documents that could be sorted by tag, each with a rule ready to make.

**Duplicates** lists files with exactly the same content (by BLAKE3 hash), biggest savings first, to keep one and send the rest to the trash.

## File tools

* **Archives.** Zip, 7z, tar and .tar.gz files open like folders in **Files**, and **Extract** unpacks one into a new folder next to it as a transfer. Paths that would land outside that folder are refused.
* **Download from a link.** **Download from a link** (next to Upload) downloads a file from the web straight into a storage location, under **Transfers**. Addresses on this computer are refused, and so are addresses on your local network except for owners and administrators.
* **Encrypted folders.** Select a folder in **Files** and press the lock to encrypt its files with a password (PBKDF2, then each file sealed with its own key; tampering is detected). Encrypted files are unreadable on the disk and in the virtual drive; names stay visible. Unlock decrypts them again. Without the password nobody can recover them, HearthDrive included. The folder's `.nexus-vault` file holds what the password is checked against; HearthDrive hides it and does not let it be changed or deleted, since the files cannot be decrypted without it.
* **Plugins.** The **Plugins** page on a computer is a store of plugins that come with HearthDrive and add commands to the puzzle button in **Files**: web-sized copies of photos, copies of photos without their location, contact sheets, renaming photos by the date taken, the text of PDFs and Office files as `.txt`, SHA-256 checksum lists (and checking files against them), and a spreadsheet of a folder's contents. Each says what it needs (read files, add new files, rename files); installing one allows exactly that, in the storage locations the owner picks, and the plugin reaches files only through a sandbox that holds it to those. Nothing is downloaded, and no plugin replaces or deletes files. A plugin can also be a folder in HearthDrive's `plugins` folder with a `plugin.json` that adds commands running one program with the file's path (for example "Convert to PDF" for `.docx` files); the owner turns each on under **Your own plugins** after seeing exactly which programs it runs, and one whose `plugin.json` changes is turned off again. Programs run directly, never through a shell, with a time limit. Only the owner installs and sets up plugins; owners and administrators use them; paired devices can do neither, so the page is not on phones.

## Programs, WebDAV and S3

**Settings** → **Programs, WebDAV and S3** opens a second address (port 47180, on this computer only unless you allow your local network) for other programs:

* **Tokens.** Make a token for each program, read-only or not, with an expiry if you like. It is shown once. A token acts as you, with your storage limits (a read-only one as a viewer) but can never change people, tokens, pairing or sign-in settings.
* **WebDAV** at `http://<address>:47180/dav/`: map it as a network drive in Windows, or use it from any WebDAV app, with any user name and the token as the password. Each storage location is a folder.
* **S3** at `http://<address>:47180/`: each storage location is a bucket, for rclone, the AWS CLI, Cyberduck and backup programs that speak S3. Use the access key and secret key shown with the token (path-style addressing; signed and multipart uploads work). Deleted objects go to the trash.
* **The HearthDrive API** at `http://<address>:47180/api/v1/` with `Authorization: Bearer <token>`, for your own scripts. It is the same API the app uses.

## Power and notifications

* **Wake-on-LAN.** A sleeping computer that allows it can be woken from **Devices** by another device on the same network. **Put to sleep** and a few other remote commands (look for changes, check for updates, pause or resume transfers) can be run on a paired computer from **Devices**.
* **Transfers and power.** While HearthDrive copies, syncs or backs up, it keeps the computer from going to sleep, and it waits while a laptop runs on battery. Both can be turned off in the transfer settings on **Transfers**.
* **Nearby devices.** Computers and phones running HearthDrive on the same local network find each other; **Add device** lists them to pair with one click (still approved on the other computer).
* **Notifications.** Windows notifications for finished or failed transfers, devices asking to pair and devices going offline, while the HearthDrive window is not in front. Choose which under **Settings**.


## Updates

Updates are built and published by GitHub Actions, not on anyone's computer, and reach every device two ways: from GitHub, and from your own paired devices over the encrypted connections they already use. A device that cannot reach any of your other devices still updates, and one with no internet gets the update from a device that has it.

* **Spreading.** Every device looks every 30 minutes (or at once with **Check now**). On GitHub it reads fixed download links (`releases/latest/download/nexus-update-<platform>.json`), not GitHub's API, which allows only 60 calls an hour from one internet address, and a household's devices share one. It also asks its online paired devices, and fetches anything newer from a paired device when one has it, otherwise from GitHub. Computers keep the packages for every platform so they can pass them on; phones keep only their own. **Also look for updates on GitHub** turns GitHub off for a device (`NEXUS_UPDATE_REPO=off` turns it off everywhere, or names another repository).
* **Checking.** A package is kept, offered or installed only if its description is signed with a key built into the app and the package matches the signed size and BLAKE3 hash, checked again right before installing. Whether a release is a beta is signed too. So neither a paired device nor anyone who could change a GitHub release can change an update, pass a beta off as stable, or roll a device back.
* **Installing on Windows.** A banner offers **Install now**. With **Install updates automatically** on (the default), the update installs by itself once the window is closed and no copy or sync is running. The installer stops the service, replaces the files and starts the service again. Development builds are not updated this way.
* **Installing on Android.** HearthDrive hands the package to Android's package installer. On Android 12 and later, with **Install updates automatically** on, it installs by itself the next time HearthDrive is in the background, without asking: Android lets an app update itself this way. The app closes while it installs; the new version starts when it is next opened. **Install now** does the same at once. On older Android, or when Android wants to, Android asks you to confirm. Either way, the first time Android asks you to allow HearthDrive to install apps. Updates install over the app only when they are signed with the same Android key as the installed app.

## Virtual drive

On Windows, Settings → Virtual drive puts your storage in File Explorer, under **HearthDrive** in the navigation pane (default folder `%USERPROFILE%\HearthDrive`). It is a cloud sync root using the Windows Cloud Files API, the mechanism OneDrive uses; no driver is installed. The code is in `crates/nexus-vdrive`.

- **Layout.** `My Files\<device>\<storage location>\...` holds this computer and every paired device; `Shared With Me\<folder> (<device>)\...` holds folders other devices shared with this one.
- **Opening files.** Folders are listed when first opened; files download from their device when an app reads them (16 MiB ahead, and up to 128 MiB when a file is read from front to back), through the node's own peer proxy.
- **Changing files.** Edited and new files are sent back to their device once the program that wrote them closes them (the device keeps the earlier content as a version); new folders, renames, moves and deletes are carried out there too, deletes going to that device's trash. What a device does not allow (a read-only location, a viewer's access) is refused in Explorer.
- **Keeping files.** Right-click → **Always keep on this device** downloads and keeps files; **Free up space** makes them cloud-only again. Explorer's Status column shows cloud / available / always available / syncing.
- **Offline cache.** Other downloaded files form a cache: up to 20 GB by default, files not opened for 30 days are cleared, and files opened often stay downloaded and are fetched again when they change. All three can be changed under Settings → Virtual drive.
- **Changes from devices** arrive within seconds (each device is asked for its changes and answers as soon as something changes). A device that cannot be reached is marked "Device offline"; its cloud-only files fail to open with a "network unavailable" error, never as empty files.
- Turning the drive off (or moving it) unregisters it and deletes its placeholders and downloaded copies, keeping anything you changed there that was not sent back yet.
