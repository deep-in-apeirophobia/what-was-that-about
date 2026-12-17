# Importing recordings

Drop files or folders onto the window, or use the **Import** section of the sidebar. Everything you import appears in the library.

![The library, with a card for each recording showing its summary and topics](images/library.png)

## Audio and video files

The app reads mp3, m4a, aac, wav, flac, ogg, opus, webm, mp4, mkv, mov and flv. A few older formats, such as wma, amr and 3gp, depend on what your system can play. When the app's own decoder can't read a file, it asks the built-in web view to decode it.

By default the app copies each file into its library, so the recording keeps working if you move or delete the original. Turn off **Settings → Library → Copy imported files into the library** to save the disk space. Deleting a recording in the app never deletes the original file.

Adobe Connect archives and flv files are the exception. The app keeps only their sound, so keep the original if you may want to [find slides](Slides.md) in it later.

Several files can wait in line. The app prepares two at a time and transcribes one at a time.

## Adobe Connect meetings

![The dialog for importing an Adobe Connect recording from its link](images/connect.png)

There are three ways in.

**By link.** Choose **Adobe Connect link…** and paste the recording's address. If the recording needs a login, open it in your browser first and copy the address from there. It then contains `?session=…`, which lets the app download the meeting as you.

**By archive.** Add `/output/download.zip?download=zip` to the recording link, download the ZIP and drop it onto the app. The extracted folder works too.

**As MP4.** Newer Connect versions can export an MP4, which imports like any other video.

Connect stores each person's microphone as a separate file. The app puts them back on one timeline, so the times in the transcript match the meeting. Screen shares are left out of playback, but you can still [get the slides out of them](Slides.md).
