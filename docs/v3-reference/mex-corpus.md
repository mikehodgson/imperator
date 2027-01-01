# Local legacy MEX compatibility corpus

**Status: VERIFIED.** Describes the opt-in test [`mex_corpus.rs`](../../crates/imp-session/tests/mex_corpus.rs), which runs output from the original MEX compiler.

The normal suite uses original independently encoded programs. Genuine legacy
compiler outputs and language text are not redistributed.

To run the optional differential corpus test, compile all 25 shipped `m/*.mex`
using an installed Maximus MEX compiler in an isolated local copy. Keep the `.mex`
and `.mh` sources beside the generated `.vm` files and a sibling `lang`
directory containing the original English MAD source/includes. Set
`IMP_V3_MEX_DIR` to the directory containing those files and run:

```text
cargo test -p imp-session --test mex_corpus -- --ignored --nocapture
```

The test uses the real VM, user repository, authorized area/class/tag/language
bindings, and confined filesystem adapter. Each script receives a fresh seeded
database, fixed clock and scripted terminal. It compiles each source with Imperator
and runs both images under the same scripted conditions. It compares transcript
bytes, exit codes, resulting user profiles and stacked input. The original
length and output fingerprints also check the fixed legacy baseline. The test
reports image sizes, not byte-for-byte image equality: Imperator can generate different
quads and allocate different temporaries for an equivalent script. Credentials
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
