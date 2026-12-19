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

## Moodle courses

If your class recordings are in Moodle, the app can find them in a course and import several at once.

1. Choose **Moodle course…** in the **Import** section of the sidebar.
2. Type your Moodle site's address and choose **Continue**. Any page of the site works. If you paste a course page, the app opens that course after you sign in.
3. Sign in with the username (or email) and password you use on the website. The app keeps the sign-in Moodle gives it, not your password.
4. Pick a course. Courses you opened recently come first.
5. The app lists the course's recordings by section, with their type, date, length and size when Moodle knows them. Tick the ones you want, or **Select all**, and choose **Import**.

The recordings download in the background and are transcribed when the downloads finish, like any other import. They keep their names from Moodle.

Recordings you imported before are marked **In library** and can't be picked again. The next time you open the course, only the new lectures are left to pick. If you delete one of them from the library, it can be imported again.

What the app finds:

| In Moodle | Imported? |
|---|---|
| Audio and video files in files, folders and pages, or embedded in course text | Yes |
| Links to audio or video files | Yes |
| BigBlueButton class recordings | Listed. They import once the app can import BigBlueButton links |
| Adobe Connect recordings in an Adobe Connect activity | Yes |
| YouTube and Aparat videos | Listed, but not yet |

The app signs in the way the Moodle app for phones does, so it works on sites where the Moodle app works. It can't sign in to sites that send you to another page to log in (single sign-on, such as a university account or Microsoft). For those, download the recordings from the website and drop them onto the app.

BigBlueButton and Adobe Connect recordings are reached through Moodle's web pages, which needs some extra conditions:

- The site must use https.
- It doesn't work with a site administrator's account.
- Moodle allows apps one web session every 6 minutes per account. If you just used the Moodle app on your phone, the app may have to wait. The course page then says so, and you can try again a few minutes later.

To remove a site and its sign-in, open **Moodle course…**, go back to the list of sites and choose the bin icon. Recordings you imported stay in your library.
