---
name: experiment
description: Try an idea that changes the codec of retro_codec, from estimate to decision. Use for better compression, faster coding or new modes.
---

1. Read `research/README.md`. Do not repeat a rejected idea without a new reason.
2. Estimate first. Often a small analysis of the recordings, or the measuring program with
   other options, shows whether the idea can work before any codec code exists.
3. Build a prototype in a `git worktree` outside of the repository. The main directory
   stays unchanged until the user decides.
4. Measure with the skill `measure`: all 2D recordings **and** several 3D recordings, all
   levels, sizes and p99 times. Report the worst recording, not only the average.
   Say which recordings were used for tuning.
5. Worth it, as a rule: 3 % smaller on the recordings it is meant for, or clearly faster,
   with nothing else getting worse. Otherwise reject it.
6. Write the result into `research/README.md`, rejected ideas too, with numbers.
7. Let the user decide. Then implement it properly: `FORMAT.md`, tests (round trip, golden,
   damaged packets), readme, changelogs, `research/sizes.txt`.
