# Screenshot baselines

- `linux-local/`: written on a local Linux machine with `pnpm test:e2e --update-snapshots`.
- `linux-ci/`: written by CI itself. Run the CI workflow by hand with `update-snapshots` ticked on
  the branch; it renders this set with CI's Chromium and commits it.

CI uses a newer Chromium build than local machines carry, and text anti-aliases a little
differently between builds, so each place compares against its own set at a 0.2% tolerance.
