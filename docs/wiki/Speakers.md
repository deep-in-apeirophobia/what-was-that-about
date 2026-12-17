# Speakers

The app can work out who speaks when. It does this on your computer, by comparing voices. It takes a few seconds per hour of audio and one extra model of 30 MB.

![The speaker list above the transcript, with three named people and a colored strip under the waveform](images/speakers.png)

## Turning it on

Install **CAM++ speaker embeddings** from **Settings → Speech models**. New transcriptions then include speakers. For recordings you already have, open the speaker button above the transcript and choose **Detect speakers**.

## Naming people

Click a name in the speaker list and type who it is. Leave **Remember this voice** on if you want the app to recognize the same person in your other recordings. The voice print is stored on your computer only, and you can delete it under **Settings → Speakers → Saved voices**.

With an OpenRouter key, **Name speakers with AI** suggests names from what is said, for example when someone is addressed by name just before answering. Hovering such a name shows the reason. The AI never replaces a name you typed.

## When it gets something wrong

| Problem | Fix |
|---|---|
| Too many or too few speakers | Set the number of speakers in the speaker list |
| One person shows up as two | Merge one into the other |
| Two people share one label | **Split in two** |
| A single sentence has the wrong speaker | **Change speaker…** in the sentence's menu |

None of these listens to the audio again, so they are instant. Names and the sentences you reassigned stay when you detect speakers again or re-transcribe.

## Using speakers

- Show only one person, or hide someone, from the sentence menu or the speaker list.
- Limit an AI question or doc to what certain people said, with **All speakers** next to the question box.
- Include names in [exports](Exporting.md).

Telling voices apart is never perfect. Two similar voices, people talking over each other and one-word replies are the hard cases. Replies under one second are too short to judge, so they get the speaker around them.
