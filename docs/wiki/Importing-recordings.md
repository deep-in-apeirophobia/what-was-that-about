# Importing recordings

Drop files or folders onto the window, or use the **Import** section of the sidebar. Everything you import appears in the library.

![The library, with a card for each recording showing its summary and topics](images/library.png)

## Audio and video files

The app reads mp3, m4a, aac, wav, flac, ogg, opus, webm, mp4, mkv, mov and flv. A few older formats, such as wma, amr and 3gp, depend on what your system can play. When the app's own decoder can't read a file, it asks the built-in web view to decode it.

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

## From a site that needs a login

Many lectures sit behind a login: your university's portal, Moodle, Adobe Connect or BigBlueButton. The app has its own small browser for them.

1. Choose **Sign in to a site…** in the **Import** section of the sidebar. A new window opens.
2. Type your university's address in the bar at the top, such as `moodle.example.edu`, and press Enter.
3. Sign in the way you always do.
4. Open the page that plays or links to the lecture. The bar lists what it finds on that page.
5. Choose **Import** next to a recording. It downloads in the background and appears in your library.

The list shows:

| In the list | What it is | Can it be imported? |
|---|---|---|
| Video file, Audio file, Media file | A video or audio player on the page, a link to a media file, or a file the page's player loaded | Yes |
| Adobe Connect recording | A link to a Connect recording | Yes |
| BigBlueButton recording | A BigBlueButton playback link, also the ones in Moodle's BigBlueButton activity | Yes |
| Stream | A live or adaptive stream (`.m3u8`, `.mpd`) | Not yet |
| Player | A player that streams in pieces, with no file behind it | No. Look for a download link on the page instead. |

If a recording you can see isn't listed, start it playing. Many players load the file only then. Clicking a download link in this window doesn't save the file; the file appears in the list instead.

The window remembers your sign-ins between sessions, in its own storage, apart from the rest of the app. Some sites sign you out when the app quits, as they would in a browser. **Clear sign-ins** signs you out of every site and deletes what the window stored.

The sites you open there can't reach your library or the app. The app reads only what's on the page you have open, and uses the site's cookies only to download the recording you chose. Your password goes only to the site.

## Adobe Connect meetings

![The dialog for importing an Adobe Connect recording from its link](images/connect.png)

There are four ways in. The easiest is to open the recording in the [sign-in window](#from-a-site-that-needs-a-login) and choose **Import**.

**By link.** Choose **Import from link…** and paste the recording's address. If the recording needs a login, open it in your browser first and copy the address from there. It then contains `?session=…`, which lets the app download the meeting as you.

**By archive.** Add `/output/download.zip?download=zip` to the recording link, download the ZIP and drop it onto the app. The extracted folder works too.

**As MP4.** Newer Connect versions can export an MP4, which imports like any other video.

Connect stores each person's microphone as a separate file. The app puts them back on one timeline, so the times in the transcript match the meeting. Screen shares are left out of playback, but you can still [get the slides out of them](Slides.md).
