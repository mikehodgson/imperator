# Local legacy MEX compatibility corpus

The normal suite uses original independently encoded programs. Genuine legacy
compiler outputs and language text are not redistributed.

To run the optional corpus test, compile all 25 shipped `m/*.mex` using an
installed v3 MEX compiler in an isolated local copy. Keep a sibling `lang`
directory containing the original English MAD source/includes. Set
`MAXIMUS_V3_MEX_DIR` to the compiled-image directory and run:

```text
cargo test -p max-session --test mex_corpus -- --ignored --nocapture
```

The test uses the real VM, user repository, authorized area/class/tag/language
bindings, and confined filesystem adapter. Each script receives a fresh seeded
database, fixed clock and scripted terminal. It asserts each script's exit state,
normalized byte count and non-cryptographic output fingerprint against recorded
snapshots without committing legacy text. Credentials
are synthetic and never exposed to scripts. Interactive area and menu requests
model a caller cancelling/returning; the directory lists one fixed fixture
(its local-timezone timestamp is normalized in the fingerprint), games decline,
and modem-only chat uses its documented local-console branch. Those services'
successful live paths are exercised by the original runtime E2E tests.

Observed ABI facts needed by this fixture: PRM string indices 0/1 are sysop/BBS,
3 is system path, 4 misc, 6 temporary, 7 IPC and 9 system log; optional unset
display/program strings conventionally contain a space. The script argument
is also a space for a default invocation. Sources: `m/prm.mh` and the scripts'
public calls. No program source or text is copied into the test.
