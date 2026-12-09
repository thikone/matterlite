# Test server scripts

Build, run and seed the Mattermost servers on the Ubuntu VM that MatterLite tests against:

- **Team server:** Team Edition built from source (`https://ubuntu`, `http://ubuntu:8065`).
- **Entry server:** the Enterprise Edition image in Docker under the free Mattermost Entry
  license, for licensed features (`https://ubuntu:8443`, `http://ubuntu:8066`).

Accounts, data, the expected starting state, live-event recipes and plugin deploys are in
[`docs/MatterLite-TestServer.md`](../../docs/MatterLite-TestServer.md) (Entry server: §16).

| Script | Does |
|---|---|
| `setup.sh` | Installs Go, PostgreSQL and a pinned Node; fetches the Mattermost commit; builds the server, `mmctl` and the web UI; installs and starts the `mattermost-dev` service; patches the config; sets up nginx with HTTPS/WSS on :443 and a test CA (`~/mm-test-ca`). Idempotent; `REBUILD=1` forces the builds |
| `seed.sh` | Creates the test users, teams, channels and posts; writes `~/mm-test-server/credentials.env` on the VM. A no-op if already seeded. `TARGET=entry` seeds the Entry server instead (`~/mm-entry-server/credentials.env`) |
| `reset.sh` | Wipes the Team server's database, uploaded files and plugins (config kept). Run `seed.sh` after it |
| `entry-setup.sh` | Installs Docker and runs the Entry server (`~/mm-entry/docker-compose.yml`); patches the same config; adds nginx on :8443. Needs `setup.sh` first. Idempotent; `RESET=1` deletes the containers and volumes for a fresh server, `MM_IMAGE` picks another image |
| `listen.mjs`, `typing.mjs` | Node helpers: print the WebSocket events a user receives; send `user_typing` as a user (`docs/MatterLite-TestServer.md` §8) |

All run on the VM; pipe them over SSH from the repository root:

```sh
ssh andrew@ubuntu 'bash -s' < script/test-server/setup.sh
ssh andrew@ubuntu 'bash -s' < script/test-server/seed.sh

ssh andrew@ubuntu 'bash -s' < script/test-server/entry-setup.sh          # RESET=1 to rebuild
ssh andrew@ubuntu 'TARGET=entry bash -s' < script/test-server/seed.sh
```
