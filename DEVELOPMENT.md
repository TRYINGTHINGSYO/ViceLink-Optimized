# Maintaining ViceLink Optimized

Use a fresh checkout of this fork. Set the second remote once with `git remote add upstream https://git.gtahub.st/NextMP/ViceLink.git`. Work from the repository root. Keep build output, test data and game installations separate.

## Branches and review

- `main` holds tested custom code. Tags can still be experimental pending live checks.
- `develop` collects reviewed changes. Start with `git switch develop`, `git pull --ff-only` and `git switch -c feature/short-name` or `git switch -c fix/short-name`. Push that branch and open a PR to develop.
- `upstream-clean` points to an original upstream commit. Never commit custom changes there. Preserve `archive/*` and `optimized-beta.10` unchanged.

## Upstream refresh

1. Run `python maintenance/project.py update`. This fetches main into upstream/main and lists both sets of changes. Check `git log --left-right --cherry-pick develop...upstream/main` and the [inventory](INVENTORY.md) for duplicate implementations.
2. From a clean develop create `git switch -c release/next`. Run `git merge --no-ff --no-commit upstream/main`. Inspect every conflict with `git diff --cc`, retain compatible changes and stage each resolution. Use `git merge --abort` to back out before committing. For selective ports use a separate feature branch and `git cherry-pick -x SHA`. Keep the baseline at the last fully integrated commit.
3. Run `python maintenance/project.py test` and `python maintenance/project.py build`. Review the combined diff, update the inventory and changelog, then commit. Push the candidate and review CI before merging into develop. Fast-forward upstream-clean to the integrated upstream SHA with `git switch upstream-clean`, `git merge --ff-only SHA` and `git push origin upstream-clean`. Stop on a diverged history.
4. Promote only the tested revision via a reviewed PR or fast-forward to main. For upstream contributions start a fresh branch from upstream/main and cherry-pick only the focused changes. Push to origin and open an upstream PR or submit a patch through the upstream forge. Keep fork infrastructure out of that patch.

## Local release

Install Python 3.11+, Git, Node.js 22+, stable Rust with the x86_64-pc-windows-msvc host and the MSVC C++ workload. Cargo uses the checked-in lockfile. Local UDP tests default to loopback. Service-dependent tests are ignored by default.

Bump `maintenance/version.txt` and the runtime identifier in mp/src/runtime.rs. Update release notes, install instructions, download links and benchmark context. Commit and run the commands below against a clean checkout. Write a reviewed UTF-8 results summary outside the repo with counts, exclusions and live verification status.

```powershell
python maintenance/project.py test
python maintenance/project.py build
python maintenance/project.py package --report ../results.txt
python maintenance/project.py verify
python maintenance/project.py deploy --stage ../fresh-update
```

Deployment extracts the mods tree to a **new** staging folder only. Review [installation and rollback](INSTALL.md) separately. Never put a working game path in automation. The Actions workflow validates PRs and uploads packages without signing, publishing or changing protected branches.

After checking the tag is new and the source and assets match, publish manually from the tested commit with GitHub CLI. Place release notes with a change summary, credit, test status and rollback instructions in a reviewed file outside the checkout.

```powershell
$tag = Get-Content maintenance/version.txt
git tag -a $tag -m "Experimental $tag"
git push origin "refs/tags/$tag"
$files = (Get-ChildItem "dist/$tag" -File).FullName
gh release create $tag @files --verify-tag --prerelease --notes-file ../release-notes.md
```

If a regression appears, restore the previous package and make a revert commit on a fix branch. Preserve published history.
