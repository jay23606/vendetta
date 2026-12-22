# Kubernetes: a project's sandbox as a pod

GitHub #809 (split from #41). A cluster is one more host a project's sandbox can run on:
`vendetta-provision-kubernetes` answers the provisioner contract (docs/plugin-authoring.md,
"Writing a provisioner") through `kubectl`, and the no-bind path SSH hosts and VMs use
(`crates/people/src/people/sandboxes/ssh_hosts.rs`) does the rest. Whole hosts (`host` calls)
and people's sandboxes stay out, as the issue says.

## What the owner sees

```toml
[hosts.lab]
tags = ["cluster"]
[hosts.lab.kubernetes]
kubeconfig = "~/.config/vendetta/lab.kubeconfig"  # required: never kubectl's default
context = "lab"                                   # required
namespace = "vendetta"                            # required
# storage_class = "fast"      # else the cluster's default
# disk = "10g"                # each of a sandbox's four volumes
# registry = "registry.example/me/vendetta-sandbox"  # where this install's image is pushed
# kubectl = "/usr/local/bin/kubectl"                  # else PATH's
```

`vendetta sandbox project add --existing DIR --host lab`, then everything as for an SSH host:
launch and schedule `--host`, tags, `start`, `stop`, `recreate`, `fetch`, `update`, `shell`,
`remove`.

## Decisions

### 1. A cluster is a `[hosts.NAME]` entry

`ssh` or `kubernetes`, exactly one. `Runtime::for_sandbox` picks the provisioner by it and
passes the table as its settings. Launches, schedules, tags, placement, image records
(`hosts.json`), pruning and the chooser's words already work by host name. Turned down:
`[clusters.NAME]` (a second word for "where else it can run" through every client) and
`runtime = "kubernetes"` (one cluster only, and settings with nowhere to live).

`kubeconfig`, `context` and `namespace` are required. Every `kubectl` gets all three as flags,
a cache folder of ours, and an environment without `KUBECONFIG`, so nothing can reach the
default context: not a typo, not a test.

### 2. Objects

Per sandbox: one StatefulSet of 0 or 1 replica, and four PersistentVolumeClaims made by
`volume_create`. No Service, Secret, ConfigMap, ServiceAccount or Role.

- **StatefulSet**, because it never runs two pods of one name: after a node is lost its pod is
  replaced only once the cluster knows the old one is gone, so two never write one clone. A
  Deployment replaces it on a timer; a bare pod is not replaced at all.
- **Claims are separate**, not `volumeClaimTemplates`, and owned by nothing: deleting or
  remaking the StatefulSet cannot take the clone.
- `start` and `stop` set the replicas and wait. Stopping deletes the pod, so what is outside
  the volumes goes, as on `recreate`; docs say so.
- **Names:** a contract name that is a DNS label of at most 47 characters is used as it is;
  any other (`_`, `.`, too long) becomes a slug and 8 hex digits of its hash. The full name and
  the contract's labels are annotations; the labels are `app.kubernetes.io/managed-by=vendetta`
  and `dev.vendetta.name`. Every write and delete selects by both labels and checks the
  annotation, so another workload of the same name is refused, never touched.
- `create` that fails deletes the StatefulSet it made, never a claim.

### 3. The pod

Passes the `restricted` Pod Security Standard; docs label the namespace to enforce it.

- `runAsUser`/`runAsGroup`/`fsGroup` 1000, `runAsNonRoot`, all capabilities dropped, no
  privilege escalation, seccomp `RuntimeDefault`, no service account token, no service links.
- **Init container** `volumes` makes `data/` in each claim as the image's user; the pod mounts
  that folder (`subPath`). The clone's folder is then the agent's own without root, and
  `lost+found` is out of the way.
- **Container** `sandbox`: the image, under its init (`catatonit`, added to the image), since a
  pod has no `--init`.
- **Container** `files`: the same image, asleep. It alone mounts the folders copied in
  read-write; `sandbox` mounts them read-only. `exec` as `root` runs here (decision 4).
- `memory` is request and limit, so a node has it before the pod starts; `cpus` is the limit,
  with a small request. `pids` has no per-pod setting: an `add` with `pids` set says the
  kubelet's `podPidsLimit` rules, and so do the docs.
- The pod selects nodes by `kubernetes.io/os=linux` and the image's architecture, so
  `describe` answers from that, and no permission on nodes is needed.

### 4. No root: a contract change

The core uses root for two things: giving volumes to the image's user, and writing folders
agents must not change. Neither needs root in a pod. In the contract:

- `Spec.copied`: the folders the core copies in. A provisioner may ignore it.
- `exec` with `user: "root"` means "as whoever may write `Spec.copied`". The core's script
  empties a folder rather than removing it (it may be a mount) and changes owners only when it
  is root.
- `make_clone` asks for root only when the clone's folder is not already the agent's.
- `own_volumes` stays the SSH hosts' (their user mapping is what it repairs).

Turned down: a root container with a few capabilities (refused by `restricted` namespaces), a
ConfigMap (1 MiB, and instructions kept in the cluster's database), letting agents write the
folders.

### 5. Images

A cluster pulls; it has no `load`.

- `Description.registry: true` says so, and the core then skips `save`/`load`.
- With `registry` set, the core tags this install's image `REGISTRY:SOURCES-ID` and pushes it
  before each create, by the new contract call `push_command` of the local runtime, with the
  owner's own `podman`/`docker` login here. Pushing what is there costs seconds.
- Without it, the pod pulls `[sandboxes] registry`, which must hold this install's image.
- The tag names its content, so it is the image's id: `image` answers the reference itself and
  `images` nothing; nodes clean up their own copies.
- **CI's image gets a tag per sources hash**, beside `:latest`, the last 30 kept. Today only
  `:latest` stays, so a pod moved to another node after the next push could not pull. `pull`
  takes the tag directly, which also ends "wait for CI: `:latest` is another commit's".
- A private registry's pull secret is the cluster's own: docs put it on the namespace's
  default service account. Vendetta never sees or writes one.

### 6. Exec, link, panes

`kubectl exec -i [-t] POD -c sandbox -- /usr/bin/env -C DIR K=V… /bin/sh -c 'exec "$@"' NAME CMD…`.
`NAME` as `$0` gives the attach pane's argv the argument the core finds it by. The reporter's
parent stays 0. Arguments reach the API server's audit log, so none may hold a prompt or a
credential: they go on stdin, as today.

### 7. A cut stream

Dropped streams are normal here (API server restarts, load balancers, sleep). In the link, for
every runtime:

- A command cut after it was sent is asked again under one `request_id` once the link is back,
  within the caller's time. The worker inside already keeps such commands (`requests.rs`), so
  it runs once and answers with its first result.
- The reporter ends when it hears nothing for three silences, so a half-open stream leaves none
  behind.
- What was copied in is remembered per connection, so a replaced pod gets its files again.

### 8. State and its reason

- `Container.reason`: the provisioner's words for a container that is not usable yet. The link
  shows it in place of "paused, restarting, or being removed": "no node has 4 GiB free", "the
  image cannot be pulled: not found", "its node stopped answering".
- Running: replicas 1, both containers running, not deleting, its node answering. Stopped:
  replicas 0 and no pod. Else busy.
- **A lost node** leaves the sandbox unreachable until the node is back or the cluster's admin
  removes it; Vendetta never forces a second pod. The reason says so.
- Each runtime is polled on its own thread, so one cluster that hangs delays nobody. A host
  whose link is healthy is asked every 15 s rather than 2 s; a link that ends asks at once.

### 9. Time

`create` and `start` where images are pulled may take 30 minutes, with progress, from the CLI
and jobs. A launch into a stopped sandbox answers with a job, as one that makes its sandbox
does, and starts once the pod runs.

### 10. Volumes and size

ReadWriteOnce, `disk` each (10g). A project's `--disk` overrides it; raising it grows the claims
at the next `recreate` where the storage class can. Storage decides what survives a lost node:
docs say node-local classes keep a sandbox on its node.

`run_once` on volumes is a pod that sleeps and is exec'd, with a deadline of its own. A running
sandbox's branches are read by `exec` instead, for every runtime: a claim may be held by one node.

### 11. Permissions

A Role in one namespace; nothing cluster-wide:

| Resource | Verbs |
| --- | --- |
| `statefulsets` | create, get, list, delete |
| `statefulsets/scale` | get, update |
| `pods` | create, get, list, delete |
| `pods/exec` | create, get |
| `persistentvolumeclaims` | create, get, list, delete, patch |
| `events` | list |
| `pods` in `metrics.k8s.io` | list (figures only) |

`setup` asks the cluster which it has and names each one missing. Docs give one manifest:
namespace with its Pod Security label, service account, Role, binding, and a NetworkPolicy that
lets nothing connect to the pods.

### 12. Nothing of the owner's inside

A clone's `origin` never carries a login: a URL's user and password are removed before it is
set or passed on, for every sandbox.

## Changes, in order

| | Change | Alone it gives |
| --- | --- | --- |
| 1 | `origin` without a login; this plan | every sandbox |
| 2 | The link after a cut (7) | SSH hosts, VMs |
| 3 | State reasons, a poll per runtime (8) | SSH hosts, VMs |
| 4 | CI tags by sources, `pull` by tag (5) | every install |
| 5 | Contract: no root, `push_command`, `registry`, times (4, 5, 9, 10) | any provisioner |
| 6 | `vendetta-provision-kubernetes` and its call tests; no config reaches it | nothing yet |
| 7 | `[hosts.NAME.kubernetes]`, docs, permissions, end-to-end tests | the feature |
| 8 | What the apps and chooser say (as the owner decides) | the same for SSH hosts |

1, 2 and 4 start together; 3 after 2; 5 after 1; 6 beside 5 once the contract types are in.

## Tests

- **Every call**, gate: a stand-in `kubectl` holding objects in a folder: exact manifests, names,
  foreign objects refused, failures and their words. It exits with an error on any call without
  all three flags.
- **A whole sandbox**, nightly, no cluster: the stand-in runs pods as `provision-fake`'s boxes.
  A stream is cut by killing, by freezing and by half-closing `kubectl`, before, during and
  after a prompt is written; the agent has each prompt once.
- **A real cluster**, nightly: two k3s nodes in rootless Podman (or a runner's Docker) with their
  own kubeconfig, network and folder, and a registry; everything removed after. Add, launch,
  prompt, attach, stop, start, drain, kill a node, restart the API server under a prompt, fail a
  create, upgrade, purge; a bystander workload in the namespace is untouched; the documented
  Role and `restricted` are what it runs under; no login found in any object, volume or log.
