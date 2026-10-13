# `sema-lang-native` candidate

This proprietary, `UNLICENSED` CPython 3.12 package exposes the in-process
runtime as `import sema_lang_native`. The distribution candidate is not
permission to redistribute or publish it.

The official PyPI JSON endpoint returned 404 for `sema-lang-native` on
2026-07-11. That point-in-time result does not reserve the name. Release remains
blocked until the owner reserves it and configures a Trusted Publisher.

`SemaProject(path)` owns one synchronous runtime Session. `call(func, arg="", module="main")` transports a string argument/result; `call_json(func, arg="null", module="main")` transports one ordinary public JSON value as serialized text. Use host `json.dumps`/`json.loads`; this is not arbitrary native-value, replay-envelope, Arrow or zero-copy transport. Failures become `RuntimeError`.

`close()` finalizes the terminal journal and is idempotent. Calls after close fail. Context exit closes without swallowing host exceptions. Used successful sessions terminate once with `run.end` outcome `ok`, failed calls with `error`, unused sessions with `session.unused`. Invalid JSON rejected before dispatch does not count as a failed Sema execution.

After genuinely building/installing the wheel in the locked CPython3.12.12 environment, run `packaging/pypi/validate_packages.py --smoke sema-lang-native`. It exercises actual exported string/JSON calls, module/default arguments, errors, normal/exceptional context exits, repeated close, post-close rejection and parsed immutable terminal journals. No model inference or host thread-safety claim is implied.
