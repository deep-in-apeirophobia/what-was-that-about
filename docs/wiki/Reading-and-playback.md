# Reading and playback

Opening a recording shows the transcript, a side panel and the player.

![A recording in the dark theme: transcript, side panel and player](images/recording-dark.png)

## The transcript

Click a sentence to play from there. While the recording plays, the current sentence is highlighted, and so is the current word when the speech model gives word times. The page scrolls along. If you scroll away, it stops following until you choose to go back to the current sentence.

After an AI analysis, the transcript is divided into chapters with a title and a one-line summary.

Each sentence has a menu, under **…** or <kbd>Shift</kbd>+<kbd>F10</kbd>:

- Play from here
- Add note
- Find related moments, in this and other recordings
- Copy the sentence, or a link to this moment that you can paste into a note
- Edit text
- Show only this speaker, or change who the speaker is

Above the transcript are the speaker list, the toggle for highlighted AI fixes, find (<kbd>Ctrl</kbd>+<kbd>F</kbd>), the text size and the side panel toggle.

Right-to-left languages are laid out right to left, also when they are mixed with English:

![A Persian lecture, laid out right to left](images/persian.png)

## The player

The waveform shows chapters as labeled bands and notes as colored diamonds. Click anywhere on it to jump there. With the speaker list open, a colored strip below the waveform shows who is talking.

Playback speed goes from 0.75× to 2×. Videos play in a small window that you can move, resize or hide with the camera button.

## Correcting the text

Choose **Edit text** in a sentence's menu. Search, exports and AI answers use your version from then on. An edited sentence no longer highlights word by word, because the word times belong to the old text.

The AI can also correct recognition errors for a whole recording. See [fixing the transcript](AI-features.md#fix-the-transcript).

## Transcribing again

Choose **Re-transcribe** in the recording's **…** menu, for example after installing a better model. Notes, speakers, chats and docs stay, because they are tied to times and not to the old text. The summary, chapters and topics belong to the old sentences and are removed, so run the analysis again. The new transcript also replaces your text edits and the AI's fixes.
