---
title: Privacy
description: What Coollab receives when you send a bug report or feedback from the app, what we do with it, and for how long we keep it.
---

# Privacy

Coollab sends nothing on its own: no telemetry, no usage statistics. Something reaches us only when you press **Send** - on a bug report, on feedback, or on the report Coollab offers after it crashed. This page says what that sends, what we do with it, and how to have it deleted.

## What a report contains

**Feedback** (an idea, something you don't like):

- your message;
- your email address, if you gave one;
- the version of Coollab you use.

**A bug report**, the same, plus:

- **this session's log**: what Coollab did since you opened it - the commands you ran, the errors it met. It starts with your system's description: operating system, processor, graphics card, memory, language and time zone. Your user name is removed from every path in it (your home folder reads `~`). The dialog has a button to open the log and read it before you send it;
- **your project**, unless you untick "Attach my project": its graphs and tables, as they are when you send the report - not the history of your edits. The images and videos it uses are not sent, only their paths, with your user name removed as in the log; the names of the people who edited it are replaced by "Person 1", "Person 2"... A project too big to send is left out, and only its size is sent;
- **a performance report**, if you recorded one (Help > Record a performance report) and leave "Attach the performance report" ticked: how long each part of Coollab took while it recorded - its frames, its background tasks, each node of the preview - and what it held in memory, with the same system description as the log. Like the log, it names your nodes and files, never your user name;
- the error the report is about, when you report one from an error message, with your user name removed from its paths as in the log.

Like any website, the server that receives a report also sees the IP address it comes from. We don't store it.

## What we do with it

We read reports to fix bugs and to decide what to work on next. If you gave your email address, we use it only about your report: to ask you a question about it, or to tell you when the bug is fixed or the feature added.

Reports are stored with Cloudflare R2, a storage service. A private channel of our Discord server is told when one arrives, with its number, its kind, the first line of the error it is about and the beginning of its message - never your email address, your log, your project or your performance report.

We keep a report for **2 months**, after which it is deleted automatically.

## When a report can't be sent

Coollab then offers to save it as a `.zip`, holding the same things, for you to send us by email or on Discord if you wish. We use what you send that way just as we use a report, and delete it when you ask. It stays in our email or Discord, though, not in the storage that deletes reports after 2 months.

## Having a report deleted

When a report is sent, Coollab shows its number. Send that number to [coollab.lib@gmail.com](mailto:coollab.lib@gmail.com), or to us on [Discord](https://discord.com/invite/QEjqnEy4aT), and we delete the report. You can also ask us what we hold about you, or to correct it.
