---
name: feature
description: The whole cycle of a change to Mau, from a worktree to a pull request merged into develop. Use when starting any feature, fix or refactor in this repo, or when asked to take a change through to the merge.
---

# A change, start to merge

Every change goes through these steps, small ones too. Skip one only when the user says so,
and say in the report that you did.

## 1. Look before you start

- Read [FEATURES.md](../../../FEATURES.md): does the feature exist in part? Which files and
  tests are its neighbours?
- Run `scripts/in-flight`. If another branch changes the same files or the same hot spot
  (FEATURES.md lists them), tell the user before you start and agree who goes first. Remove
  the worktrees it flags as already merged.
- For anything larger than a fix, say in two or three lines what you'll build and where, and
  wait for a yes.

## 2. A worktree of your own

```sh
git fetch -q origin && git worktree add ../mau-<name> -b <name> origin/develop
cd ../mau-<name> && scripts/build-ios-core && (cd ios && xcodegen generate)
```

`<name>` is short and says what it is (`recent-tab`, `omp-forms`). Work only in this worktree.
The develop checkout, `../mau-develop`, is where merges are pulled and the local host is
built from; make it once if it isn't there: `git worktree add ../mau-develop develop`.

## 3. Build it

- Follow CONTRIBUTING.md: the style of the code around you, strings in
  `Localizable.xcstrings` with Russian, nothing private leaving the device.
- Protocol changes stay readable by older apps and hosts (AGENTS.md).
- Tests come with the change: a unit test for logic (`host/` Rust tests, `ios/Tests`), a UI
  test (`ios/UITests/MauUITests.swift`) or a phone tour step
  (`ios/UITests/MauPhoneTour.swift`) for what is on screen.
- Update FEATURES.md: the feature's entry, its files, its tests.
- Commit as you go: a short imperative title, a body that says why.

## 4. The pull request

```sh
git push -u origin <name>
gh pr create --fill --base develop   # then edit the body: what and why, how it was tested
```

Review it with an agent that didn't write it: the `code-review` skill at `high` on the
branch. Fix what is real, answer what isn't, push.

## 5. Test the change

Bring the branch up to date with develop first (`git fetch && git rebase origin/develop`, then
`git push --force-with-lease`) and run `scripts/in-flight` again. Then run the tests of this
change only, not the full regression (that one runs before a release, see `testflight`):

- Rust and Go when `host/`, `core/` or `push/` changed (`cargo test`, `go test`, as in
  AGENTS.md); the iOS unit tests when the app changed.
- The UI tests that cover the change on the simulator
  (`ONLY="-only-testing:MauUITests/<Class>/<test>" scripts/test-ios`); for the watch,
  `scripts/test-watch [<test>]`, and look at the shots in `build/watch/shots`.
- Its phone tour steps on the real iPhone when it is reachable, all in one run
  (`scripts/phone-test -b MauPhoneTour/<step>,MauPhoneTour/<step2> SANDBOX_SUB=run<N>`), then close every sandbox
  pane left in Herdr (`herdr pane list`, `herdr pane close` for those under `~/mau-sandbox`).

Put a short table of what ran in the PR as a comment.

## 6. Merge and clean up

When CI is green (the `cla` check fails for the owner's own commits: ignore it) and the
change's tests passed:

```sh
gh pr merge <n> --merge --delete-branch
cd ../mau-develop && git pull -q --ff-only   # out of the worktree before removing it
git worktree remove ../mau-<name> && git branch -D <name>
```

If the change touched `host/`, run `scripts/local-host` from `../mau-develop` so the phone keeps
talking to develop's host.

Don't ship: no TestFlight build, no deploy unless the user asks (the `testflight` and
`deploy` skills), and no release into `main` (the `regression` skill) unless the user asks.
Tell the user in two or three lines what changed and that it is in develop.
