---
name: testflight
description: Ship a Mau iOS build to TestFlight from main with the App Store Connect API key. Use only when the user asks for a build ("собери и кинь сборку", "ship to TestFlight", "new build"); merging a pull request does not mean shipping.
---

# A TestFlight build

Do the whole chain yourself; don't ask the user how to deliver it.

1. Be on main in the main checkout, up to date, with nothing uncommitted. Every pull request
   that should be in the build is merged.
2. What's in main went through a release: the full regression (the `regression` skill) passed
   on develop and develop was merged into main. Pull requests into develop run only their own
   tests, so a release runs everything once.
3. If the build needs a host or server change that isn't out yet, deploy that first (the
   `deploy` skill): the order is relay, push server, host, then the app.
4. Run it:

   ```sh
   scripts/testflight
   ```

   It bumps `CURRENT_PROJECT_VERSION` in `ios/project.yml`, commits "Build N" on main,
   rebuilds the core framework, archives Release, uploads, and pushes the bump only after the
   upload succeeded. Logs are in `build/testflight/<N>/`.
   After a failed upload, fix the cause and run `NO_BUMP=1 scripts/testflight`.
5. Bring the bump back into develop, so the two don't part:
   `gh pr create --base develop --head main --title "Build N into develop" --body ""` and
   `gh pr merge <n> --merge` (never `--delete-branch`).
6. Tell the user in one line: build N is uploaded and what's in it since the last build
   (`git log --oneline <previous "Build" commit>..HEAD --merges`: the pull requests merged since).

The key IDs, issuer and team come from `~/.config/mau/release.env`; the key itself is in
`~/.appstoreconnect/private_keys/`. Never print or commit them.

`MARKETING_VERSION` (0.3, …) changes only when the user says so.
