# Error codes

Most errors in the HearthDrive app end with a code such as `HD-2001`. Click it to see what it
means, or look it up here or in Settings › About › Error codes.

Made from `crates/nexus-common/errors.json`; change it there.

## People, signing in and permissions

| Code | Message | What it means | What to do |
| --- | --- | --- | --- |
| `HD-1001` | That password is not right | The password entered does not match this account. | Type it again and check Caps Lock. An owner can set a new password in Settings. |
| `HD-1002` | That code is not right | The two-step code is wrong, was used already, or has run out. | Wait for a new code and enter it. Check that the phone sets its clock automatically, or use a recovery code. |
| `HD-1003` | This account is locked. Ask an owner to unlock it. | An owner locked this account. | Ask an owner to unlock it in Settings. |
| `HD-1004` | Your role does not allow this action | Your role on this device does not include this action. | Ask an owner or administrator for a higher role. |
| `HD-1005` | Paired devices cannot do this | This can only be done by a person signed in on the device itself. | Do it on that device. |
| `HD-1006` | This can only be changed on the computer itself | This setting cannot be changed from another device. | Open HearthDrive on that device and change it there. |
| `HD-1007` | This is the only owner. Make someone else an owner first. | Every HearthDrive needs at least one owner. | Make another person an owner, then try again. |
| `HD-1008` | The name "{name}" is already taken | Someone on this device already has that user name. | Choose another name. |
| `HD-1009` | Use a password of at least 8 characters | The password is shorter than HearthDrive allows. | Choose a longer one. |
| `HD-1010` | This node is already set up | This device already has an account. | Sign in instead. |
| `HD-1011` | Incorrect username or password | No account on this device has that name with that password. | Check both, and Caps Lock. Each device has its own accounts, so use the one of the device you are signing in to. |
| `HD-1012` | Everyone who signs in here must use two-step sign-in | An owner or administrator requires two-step sign-in on this device. | Keep it on. If you lost your authenticator app, use a recovery code, or ask an owner to reset it. |

## Files and storage

| Code | Message | What it means | What to do |
| --- | --- | --- | --- |
| `HD-2001` | {storage} is offline | The drive or folder of this storage location cannot be reached. | Connect the drive and check that the folder still exists, then try again. |
| `HD-2002` | {storage} is read-only | This storage location is set to read-only, so nothing in it can be changed. | Use another location. To change this one, remove it in Storage and add it again without Read-only; its files stay where they are. |
| `HD-2003` | Not enough free space on {storage} ({needed} bytes needed, {free} available) | The drive does not have room for this. | Free up space on that drive, or use another storage location. |
| `HD-2004` | Extracting needs {needed} MB and {storage} has {free} MB free | The files in the archive take more room than the drive has. | Free up space on that drive, or extract somewhere else. |
| `HD-2005` | "{name}" already exists here | There already is a file or folder with that name. | Choose another name, or rename or move the other one first. |
| `HD-2006` | "{name}" already exists in the destination | The folder you are moving to already has something with that name. | Rename one of them first. |
| `HD-2007` | "{name}" was just moved or renamed. Refresh and try again. | The item changed while this was being done. | Refresh the list and try again. |
| `HD-2008` | A folder cannot be moved into itself | The destination is inside the folder being moved. | Choose a folder outside it. |
| `HD-2009` | This location overlaps the storage root "{storage}" | The folder contains, or is inside, a storage location you already added. | Use the existing location, or remove it before adding this one. |
| `HD-2010` | {path} contains or is inside the system location {system}. Choose a dedicated folder instead. | Windows keeps its own files there, so HearthDrive does not serve it. | Choose a folder that only holds your own files. |
| `HD-2011` | HearthDrive's own data folder cannot be a storage root | HearthDrive keeps its database and keys there. | Choose another folder. |
| `HD-2012` | That folder is reserved for HearthDrive | HearthDrive uses this folder inside the storage location for its own files. | Choose another folder. |
| `HD-2013` | {storage} is still being indexed; try again shortly | HearthDrive is still listing what is in this storage location. | Wait for the scan in Storage to finish, then try again. |
| `HD-2014` | Waiting for {storage} to finish indexing | Sync and backup start once the storage location is listed completely. | Nothing to do: it continues by itself when the scan finishes. |
| `HD-2015` | A scan is already running | This storage location is being scanned now. | Wait for it to finish. |
| `HD-2016` | Converting videos needs ffmpeg installed on this computer | The browser cannot play this video as it is, and ffmpeg, which converts it, is missing. | Install ffmpeg on the computer that has the video, or download the file and play it there. |
| `HD-2017` | That is not this folder's password | The password does not open this encrypted folder. | Type it again. It can differ from your sign-in password, and it cannot be recovered. |
| `HD-2018` | HearthDrive can open .zip, .7z, .tar and .tar.gz archives | This kind of archive is not supported. | Download it and open it with another program. |
| `HD-2019` | the encrypted file was changed or damaged | The content of an encrypted file does not match its protection. | Restore the file from an earlier version or a backup. |

## Devices and pairing

| Code | Message | What it means | What to do |
| --- | --- | --- | --- |
| `HD-3001` | {device} is not reachable right now ({why}) | No connection to that device could be made. | Check that it is on, online and running HearthDrive, then try again. |
| `HD-3002` | {device} did not answer in time | The device was connected but took too long to answer. | Try again. If it keeps happening, restart HearthDrive on that device. |
| `HD-3003` | {device} did not answer ({why}) | The connection to the device ended before it answered. | Try again in a moment. |
| `HD-3004` | the reply did not come from {device} | The answer was not signed with the key of the device you paired. | If HearthDrive was reinstalled there, remove the device and pair it again. Otherwise do not trust that connection. |
| `HD-3005` | {device} is blocked. Unblock it on the Devices page first. | You blocked this device. | Unblock it in Devices if you trust it again. |
| `HD-3006` | This device is blocked | The other device blocked this one. | Unblock this device there, in Devices. |
| `HD-3007` | This pairing code is invalid or has expired. Create a new one. | Pairing codes work once and for a short time. | Choose Add device on the first computer and use the new code. |
| `HD-3008` | This invitation has been used too many times. Create a new one. | Too many devices tried this code. | Choose Add device on the first computer and use the new code. |
| `HD-3009` | This pairing link has expired. Create a new one on the other computer. | Pairing links only work for a short time. | Choose Add device on the other computer and use the new link. |
| `HD-3010` | The computer that answered is not the one in the pairing link. Nothing was paired. | The key of the computer that answered differs from the one in the link. | Create a new link on the right computer. If it happens again, check the network you are on. |
| `HD-3011` | The device's key does not match its connection | The device said it has one key but connected with another. | Restart HearthDrive on the new device and pair again. |
| `HD-3012` | The device could not prove it owns its key | The new device did not sign its request correctly. | Restart HearthDrive on the new device and pair again. |
| `HD-3013` | Could not reach {device}. Make sure HearthDrive is running there and both computers are online. ({why}) | The computer that made the pairing link could not be reached. | Keep HearthDrive open there, check both internet connections, and open the link again. |
| `HD-3014` | Turn on remote access first, so the other device can connect to this computer. | Other devices cannot connect while remote access is off. | Open Devices and, under Connections, turn on Allow access from my devices. |
| `HD-3015` | Not available to other devices | That part of HearthDrive only answers on the device itself. | Do it on that device. |
| `HD-3016` | This is not a HearthDrive pairing link | The text is not a pairing link, or part of it is missing. | Copy the whole link from the other computer, or scan its QR code. |
| `HD-3017` | This pairing link needs a newer version of HearthDrive | The other device runs a newer HearthDrive than this one. | Update HearthDrive on this device, then open the link again. |

## Transfers, sync and backup

| Code | Message | What it means | What to do |
| --- | --- | --- | --- |
| `HD-4001` | The copy differs from the original (BLAKE3). The original may have changed while it was copied | The check after copying found different content, so the copy was not kept. | Copy it again once nothing is writing to the original. If it repeats, check the drives in Drive health. |
| `HD-4002` | Upload is larger than declared | More data arrived than the upload announced. | Upload the file again once nothing is writing to it. |
| `HD-4003` | Connection lost during upload | The connection to the service dropped while uploading. | Choose the same file again: a large upload continues where it stopped. |
| `HD-4004` | {person} no longer has an account here | The person who set this up was removed, so it cannot run in their name. | Remove it and set it up again as yourself. |
| `HD-4005` | HearthDrive is not allowed to read your photos and videos | The phone has not given HearthDrive access to photos. | Allow photos and videos for HearthDrive in the phone's settings. |
| `HD-4006` | This computer can no longer read the backup's key. Open the backup again with its recovery key | The key saved for this backup cannot be unlocked by this Windows account. | Open Backups, choose Open a backup, and enter the recovery key. |
| `HD-4007` | The recovery key does not open this backup | The key is valid but belongs to another backup. | Find the recovery key that was shown when this backup was made. |
| `HD-4008` | This backup is encrypted. Enter its recovery key | This backup can only be opened with its recovery key. | Enter the key that was shown when the backup was made. |
| `HD-4009` | That is not a valid recovery key. Check it for typing mistakes | The key is incomplete or a character is wrong. | Compare it with your copy, character by character. |

## Sharing and the internet

| Code | Message | What it means | What to do |
| --- | --- | --- | --- |
| `HD-5001` | GitHub could not be reached ({why}) | The check for updates could not reach GitHub. | Check the internet connection. HearthDrive tries again by itself. |
| `HD-5002` | This file is larger than the Send service accepts | The Send service has a size limit. | Share it with From this computer, which has no such limit. |
| `HD-5003` | This Send service needs an account; choose another in Sharing | The chosen Send service does not take uploads from everyone. | Choose another service in Sharing, or use From this computer. |
| `HD-5004` | The Send service could not store the file ({status}) | The Send service answered with an error. | Try again later, or use From this computer. |
| `HD-5005` | HearthDrive does not download from {host} | Download from a link does not reach into the home network or this computer. | Use a public web address, or copy the file another way. |

## Terminal and plugins

| Code | Message | What it means | What to do |
| --- | --- | --- | --- |
| `HD-6001` | Only the owner can open a terminal | A terminal can do anything on the device, so it is only for its owner. | Ask the owner to do it. |
| `HD-6002` | The terminal is turned off on this device. Turn it on there in Settings › Terminal | The device does not allow terminals. | On that device, open Settings › Terminal and turn it on. |
| `HD-6003` | This terminal has ended | The terminal was closed or its shell stopped. | Open a new one. |
| `HD-6004` | {count} terminals are already open on this device. Close one first | A device runs a limited number of terminals at once. | Close one you no longer need. |
| `HD-6005` | Could not reach {server} on port {port}. Open Termux and run sshd, then try again | The SSH server in Termux is not answering. | Open Termux, run sshd, and check the port in Settings › Terminal. |
| `HD-6006` | The SSH server's key has changed since HearthDrive last connected. If you reinstalled Termux, choose Forget the server in Settings › Terminal | This is not the same SSH server as before. | Choose Forget the server only if you reinstalled Termux. |
| `HD-6007` | Termux did not accept HearthDrive's key. Run the setup command from Settings › Terminal in Termux, then try again | HearthDrive's key is not in Termux. | Copy the setup command from Settings › Terminal into Termux. |
| `HD-6008` | Only the owner can install plugins or change them | Plugins are managed by the owner. | Ask the owner. |

## The app and updates

| Code | Message | What it means | What to do |
| --- | --- | --- | --- |
| `HD-7001` | The HearthDrive service is not reachable | The app cannot reach its background service, which does the work. | Wait a few seconds. If it stays like this, quit HearthDrive from the tray and open it again. |
| `HD-7002` | The HearthDrive background service was not found at {path}. Build it with `cargo build -p nexus-core`. | nexus-service.exe is missing from the folder HearthDrive is installed in. Antivirus software sometimes removes it. | Install HearthDrive again, and check what your antivirus removed. |
| `HD-7003` | The HearthDrive service did not start in time. Its logs are in {path} | The service started but did not answer, or stopped again. | Open HearthDrive again. After an update, the first start can take a while. The logs in that folder say more. |
| `HD-7004` | Could not start the HearthDrive service: {why} | Windows refused to start nexus-service.exe. | Restart the computer. If it continues, install HearthDrive again. |
| `HD-7005` | HearthDrive is already installed on this computer with its setup program, and that copy is running. Keep using that one, or uninstall it in Windows Settings › Apps to use this copy from the Microsoft Store instead, which starts fresh and needs to be set up and paired again. | Two copies of HearthDrive cannot run at once. | Keep one of them. |
| `HD-7006` | The update package was changed on disk, so it was removed | The downloaded update no longer matches its signature. | Choose Check now in Settings to download it again. |
| `HD-7007` | Starting at sign-in was turned off in Windows. Turn HearthDrive on in Windows Settings › Apps › Startup | Once turned off in Windows, only Windows can turn it on. | Open Windows Settings › Apps › Startup. |

## General

| Code | Message | What it means | What to do |
| --- | --- | --- | --- |
| `HD-9001` | Not found | The item no longer exists, or you may not see it. | Refresh the list. It may have been moved, renamed or deleted. |
| `HD-9002` | Something entered is not valid | HearthDrive cannot use what was entered. The message says what is wrong. | Change it as the message says. |
| `HD-9003` | That path is not allowed | The path leaves its storage location, or Windows does not allow the name. | Use a name without \ / : * ? " &lt; > \| and stay inside the storage location. |
| `HD-9004` | This does not fit what is there now | Something changed meanwhile, or already exists. | Refresh and try again. |
| `HD-9005` | Not allowed | Your role, the storage limits of your account or device, or Windows does not allow this. | Ask an owner or administrator. For a file, check its permissions in Windows. |
| `HD-9006` | Sign in needed | You are not signed in, or your session ended. | Sign in again. If it happens while signing in, check the user name and password. |
| `HD-9007` | Not available right now | Something this needs is not available at the moment. The message says what. | Try again later. |
| `HD-9008` | Not enough free space | A drive does not have room for this. | Free up space, or use another storage location. |
| `HD-9009` | Too many attempts | There were too many tries in a short time. | Wait a few minutes, then try again. |
| `HD-9010` | Another device or service did not answer | A paired device or an internet service could not be reached, or answered badly. | Check that it is on and online, then try again. |
| `HD-9011` | Database error | HearthDrive's database could not do what was asked. It may be busy, or its drive full. | Try again in a minute, and check the free space on the drive HearthDrive is installed on. |
| `HD-9012` | A file could not be read or written | Windows reported a problem with a file or drive. Another program may have the file open. | Close programs using the file and try again. Check the drive in Drive health. |
| `HD-9013` | Something went wrong in HearthDrive | This is probably a mistake in HearthDrive. | Try again. If it repeats, report it with this code and what you were doing. |
| `HD-9014` | This HearthDrive service does not support this yet. It may be an older version: restart HearthDrive, or update the device it runs on. | The app is newer than the service it talks to. | Update HearthDrive on both devices, then restart it. |
