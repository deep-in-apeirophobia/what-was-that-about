# Importing recordings

Drop files or folders onto the window, or use the **Import** section of the sidebar. Everything you import appears in the library.

![The library, with a card for each recording showing its summary and topics](images/library.png)

## Audio and video files

The app reads mp3, m4a, aac, wav, flac, ogg, opus, webm, mp4, mkv, mov and flv, BigBlueButton's Opus recordings included. A few older formats, such as wma, amr and 3gp, depend on what your system can play. When the app's own decoder can't read a file, it asks the built-in web view to decode it.

By default the app copies each file into its library, so the recording keeps working if you move or delete the original. Turn off **Settings → Library → Copy imported files into the library** to save the disk space. Deleting a recording in the app never deletes the original file.

Adobe Connect archives and flv files are the exception. The app keeps only their sound, so keep the original if you may want to [find slides](Slides.md) in it later.

Several files can wait in line. The app prepares two at a time and transcribes one at a time.

## From a link

Choose **Import from link…** and paste the address. The dialog says what kind of recording it recognizes. Three kinds work:

- **An audio or video file**, linked directly: an address that ends in `.mp3`, `.mp4`, `.webm` and so on.
- **A BigBlueButton recording** (below).
- **An Adobe Connect recording** (below).

The app downloads the recording in the background and transcribes it when the download is done.

## BigBlueButton recordings

Paste one of these:

- the address of the playback page, such as `https://bbb.example.org/playback/presentation/2.3/…`
- in Moodle, the link of the recording in a BigBlueButton activity (it contains `bbb_view.php` and `href=`)

The recording is named after the meeting. The app downloads the meeting's sound, then the slides: each slide appears once in the [Slides](Slides.md) tab, with every time it was shown, marked "Imported". You don't need ffmpeg for that. If someone shared their screen, the app downloads the screen share too, and **Find slides** looks for slides in it.

Some BigBlueButton servers protect their recordings, so only people who are signed in can watch them. The app can't download those from a pasted link, and it tells you so.

Only recordings in BigBlueButton's usual "presentation" format can be imported.

## Adobe Connect meetings

![The dialog for importing an Adobe Connect recording from its link](images/connect.png)

There are three ways in.

**By link.** Choose **Import from link…** and paste the recording's address. If the recording needs a login, open it in your browser first and copy the address from there. It then contains `?session=…`, which lets the app download the meeting as you.

**By archive.** Add `/output/download.zip?download=zip` to the recording link, download the ZIP and drop it onto the app. The extracted folder works too.

**As MP4.** Newer Connect versions can export an MP4, which imports like any other video.

Connect stores each person's microphone as a separate file. The app puts them back on one timeline, so the times in the transcript match the meeting. Screen shares are left out of playback, but you can still [get the slides out of them](Slides.md).
