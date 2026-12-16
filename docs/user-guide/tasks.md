# Tasks

[Wiki home](../README.md) › User guide

Lectures and meetings are full of things to do afterwards: hand in an exercise, read a
chapter, send a follow-up email. The **Tasks** page collects them in one list across all your
recordings, sorted by deadline, each linked back to the moment it was said. The AI analysis
can find these items for you, and you can also write tasks by hand, with or without an AI key.

![Tasks page with tasks grouped by deadline](../images/tasks.png)

## How tasks get on the list

There are three ways:

1. **From a recording's Summary**, one at a time or all at once (needs an analysis).
2. **Automatically after every analysis**, if you turn that on in Settings.
3. **By hand**, by typing into the **Add a task…** field at the top of the Tasks page.

### What the analysis finds

When you [analyze a recording](ai-features.md#analyze-a-recording), the AI picks out what
someone has to do after it: assignments, readings, projects, exam preparation and follow-ups.
Each item gets:

| Field | Meaning |
|---|---|
| **Text** | The task as a short instruction, for example "Read chapter 3" |
| **Details** | Useful context: pages, exercise numbers, where to hand it in |
| **Kind** | Assignment, Reading, Project, Exam prep, Follow-up or Other |
| **Priority** | High, Medium or Low. Items are listed most important first |
| **Who** | Who should do it, as named in the recording (optional) |
| **Due date** | A date, when one can be worked out |
| **Deadline as said** | The words used, such as "by Friday" or "before next session" |
| **Moment** | When it was said; click to hear it |

**How deadlines are worked out.** Relative deadlines ("by Friday", "in two weeks") are counted
from the day the recording was **added to the library**. Deadlines that depend on a schedule
the app can't know ("next session") keep their words but get no date. You can add the date
yourself later.

An analysis keeps at most 40 action items, and drops duplicates with the same wording.

### Add action items from the Summary

1. Open a recording that has been analyzed and go to the **Summary** tab.
2. Under **Action items**, click **Add** next to an item, or **Add all to tasks** at the top
   of the section to add every one. If some are already added, that button says how many are
   left ("Add the other 3").
3. A message confirms it ("Added to your tasks") with a link: **Open tasks**.

Once an item is on your list, its **Add** button turns into **View task**, which opens the
Tasks page with that task highlighted. When all items are added, the section header shows
**In your tasks**. The Summary then shows each task as it is now: if you rescheduled it or
changed its priority, you see the new values, and "Done" once you ticked it off.

### Add action items automatically

Turn on **Settings → AI features → Add action items to Tasks**. From then on, every analysis
puts the items it finds straight on your task list. It is off by default, so analyses don't
fill your list unless you ask.

### Write a task by hand

Type into **Add a task…** at the top of the Tasks page and press <kbd>Enter</kbd> or click
**Add**. The new task is highlighted in the list. To add a due date, kind or details, open it
(see [Edit a task](#edit-a-task)).

The **Add a task…** field stays at the top while you scroll.

## How the list is organized

Tasks are grouped by deadline. Empty groups are hidden.

| Group | What's in it |
|---|---|
| **Overdue** (red) | Open tasks whose due date has passed |
| **Today** (amber) | Due today |
| **Next 7 days** | Due within a week |
| **Later** | Due more than a week from now |
| **No due date** | No date (a deadline in words only, like "next session", lands here too) |
| **Done** | Ticked off (shown in the **All** view) |

Within a group, tasks are ordered by nearest due date, then priority (High first), then the
oldest first. Done tasks show the most recently finished first. Groups update at midnight:
what was "Today" becomes "Overdue".

### Reading a task row

Each row shows:

- a **checkbox** to mark it done;
- the **title** (click to edit) and, for open tasks, its **details**;
- the **due date chip**, such as "Today", "Tomorrow", a weekday within the week, or a date
  like "Dec 12". Hover it for the full date, how many days are left or overdue, and the words
  that were said;
- the **kind**, plus "· High" or "· Low" when the priority isn't Medium;
- **who** should do it, if known;
- the **recording** it came from, with the time it was said. Click it to open the recording
  and play that moment;
- a **⋯** menu (**Task actions**).

### The sidebar badge

The **Tasks** entry in the sidebar shows how much is due:

- "**3 due**" in amber when tasks are due today;
- in red as soon as any task is overdue;
- just the number of open tasks when nothing is due yet.

Hover it for the breakdown, for example "Tasks (2 due, 1 overdue)".

## Filter the list

Above the list, on one row:

- **Show**: **Open** (default), **Done** or **All**, each with a count.
- **Kind**: **All kinds** or one kind (Assignments, Reading, Projects, Exam prep, Follow-ups,
  Other), each with a count. This picker only appears once you have tasks of more than one
  kind.
- **Filter…**: type to match the title, details, who, the recording's title or the deadline
  words. Like the library search, it ignores case and treats Arabic and Persian letter and digit
  variants as the same (ي/ی, ك/ک, ۳/3).

If nothing matches, click **Clear filters**.

You can also find tasks from anywhere with **Search everything**
(<kbd>Ctrl</kbd>/<kbd>⌘</kbd>+<kbd>K</kbd>): it searches task titles, details and who. Picking
a task there opens the Tasks page with that task highlighted.

## Work with tasks

### Mark a task done

Click the round checkbox. In the **Open** view the task leaves the list and a message appears
("Marked done") with **Undo**. In the **Done** view, clicking it reopens the task ("Reopened").
In **All**, the task moves to the **Done** group.

### Change the due date

Click the due date chip (or **Add due date** if it has none). Quick choices:

- **Today**
- **Tomorrow**
- **In a week**
- **No due date** (only when it has one)
- **Pick a date…** opens the edit dialog with the calendar.

The task moves to its new group and is briefly highlighted there.

### Change the priority

Open **⋯** and pick **High**, **Medium** or **Low** under **Priority**.

### Edit a task

Click the title, or choose **Edit…** in the **⋯** menu. The **Edit task** dialog has:

| Field | Notes |
|---|---|
| **Task** | The title (required) |
| **Details** | "Pages, exercise numbers, where to hand it in…" |
| **Kind** | Assignment, Reading, Project, Exam prep, Follow-up or Other |
| **Priority** | High, Medium or Low |
| **Due date** | A calendar field; below it, the date in words ("in 5 days") |
| **Who** | Optional |

Under the dialog's title you see where the task came from: the deadline as it was said
("Deadline as it was said: “by Friday”"), or the recording's name. Press **Save** or
<kbd>Enter</kbd>.

### Delete a task

Choose **Delete task** in the **⋯** menu. It is removed at once, with an **Undo** button in
the message that appears. Undo brings back the same task, including its link to the recording
and the deadline words.

## When a recording is deleted

Tasks stay on your list when you delete the recording they came from. The recording link on
the task is then greyed out ("The recording was deleted"), but the title, deadline and other
fields remain.

## Keyboard tips

- <kbd>Tab</kbd> moves between the checkbox, the date chip and the **⋯** menu of each row.
- After you tick off or delete a task, focus moves to the next task's checkbox, so you can work
  down the list with the keyboard.
- <kbd>Enter</kbd> in **Add a task…** adds the task; <kbd>Enter</kbd> in the edit dialog saves.
- <kbd>Esc</kbd> closes the edit dialog.

## Troubleshooting

- **"No tasks yet" even though I analyzed a recording.** Action items are not added
  automatically unless **Add action items to Tasks** is on. Add them from the recording's
  **Summary**, or turn the setting on.
- **A deadline has no date.** The recording said something like "next session", which the
  app can't turn into a date. Click **Add due date** and pick one.
- **A date seems off by a few days.** Relative deadlines count from the day the recording was
  added to the library, not from when the lecture happened. Fix the date in the edit dialog.
- **"Couldn't load tasks".** Click **Try again**. If it keeps happening, see the
  [FAQ](faq.md).

## See also

- [AI features](ai-features.md): Analyze, which finds action items
- [Search, notes and topics](search-notes-topics.md): notes and the search palette
- [Transcripts and player](transcripts-and-player.md): jumping to the moment a task was said
- [Data and search](../technical/data-and-search.md): how tasks are stored
