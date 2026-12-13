# Apps: transport tests

What app transport changes run beyond unit tests ([Apps](apps.md)). Each pairs with the real plugin on owned state.

- `plugins/app/src/app_server/tests/` runs the whole plugin in process against a stand-in worker (`plugin.rs`); put new transport tests there. `tests/app_transport.py` (nightly) keeps only the worker-side parts.
- Media or marks changes: `tests/app_media.py` (real OMP on synthetic loopback model traffic).
- How a message resumes an exited conversation: `tests/app_resume.py`.
- Mute or reference changes: `tests/app_mute_references.py`.
