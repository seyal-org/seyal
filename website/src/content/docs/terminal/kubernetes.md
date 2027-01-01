---
title: Kubernetes
description: Open panes on a cluster, see which context and namespace a pane is on, and work with its pods.
---

Run `kubectl` and your usual tools in a pane, as you would in any terminal. Seyal also has its own Kubernetes views and actions, described below. Check the context before a change that matters, and use a test cluster while you learn the setup.

## Kubernetes contexts

Seyal can list your Kubernetes contexts, open a pane on one, and tell you which context a pane is on.

In the window:

- **Quick Connect.** A context you opened shows under **Recent**, and the `k8s` word lists all contexts.
- **Kubernetes page.** The Connections view lists each context from your kubeconfig and searches **Find a context**. For the selected one, type a namespace and press **Open Shell** (Return) for a new tab, or Option+Return (Alt+Return on Linux) for a split to the right. Seyal reads the list with your own `kubectl` when the view opens. A context whose context, cluster, user or namespace name is over 253 bytes is listed with the reason and cannot be used. A line above the list says why something could not be read, and how many contexts were left out. **Space** presses the button that has the keyboard. A context typed by its exact name is listed first and is the one **Return** opens; part of a name lights the first match.
- **Pane badge.** A pane opened on a context shows the context and namespace after its title, for example `prod · payments`. It shows them only while its shell is at the prompt or one of your `kube.tools` programs is in front. While anything else runs there (an editor, a script, `ssh`, `sudo`), and once you change `KUBECONFIG` inside the pane, it says `unknown` rather than guess (a `kubectl config use-context` in the pane is followed: see **Switching in the shell** below). A new pane gets its badge once its shell has shown a prompt; that needs shell integration (zsh, bash and fish, with `terminal.shell_integration` on). While kubectl, k9s or another of your `kube.tools` programs runs in any other pane, that pane shows the context the program is using. An open window can take up to about ten seconds to catch up.
- **Environment label.** A pane opened on a labelled context shows the label. If the pane's shell then stops using the pane's own kubeconfig (`KUBECONFIG` changes), a label such as `staging` goes, because it may no longer be true. A protected label such as `prod` stays with its lock until you close the pane. **Not in release 1.0.0:** when you switch to another cluster inside the kubeconfig Seyal gave the pane (for example with `kubectl config use-context`), the name and the label follow, also from a protected cluster to one that is not. Programs that are still running keep the cluster they started with. While Seyal does not know the new cluster, the pane counts as protected.
- **Tab names.** **Not in release 1.0.0.** A tab you did not name is called after where its pane is: the saved host's name, the server you typed, or the Kubernetes context, with its label beside it (`prod`, `staging`) in the sidebar. Three clusters and two servers open at once are five different tabs. A name you typed always wins, and an agent's tab keeps the agent's title.
- **Switching in the shell.** **Not in release 1.0.0.** When you run `kubectl config use-context` or `set-context --current` in a pane Seyal opened on a context, the pane's badge, its tab name and its label follow to the new context, because kubectl writes the switch into that pane's own file and Seyal reads that file. Programs that were already running in the pane before the switch, such as a `kubectl logs -f`, a port forward or a shell inside a pod, keep the cluster they started with; only commands you start afterwards use the new one. If the pane's shell stops using that file (you change `KUBECONFIG`), or a context name cannot be read exactly, Seyal cannot say where the pane is: the badge says `unknown`, the pane counts as protected (a lock and **unknown**, and agents need a grant that includes protected targets) until a place is known again.
- **Change a pane's cluster or namespace.** **Not in release 1.0.0.** Click the context in a pane's header, or press the keys of **Change Pane's Kubernetes Context or Namespace…** (type `cluster` in the palette; you can bind it to a key under Shortcuts). With VoiceOver, the pane has a button **Change cluster or namespace**. The menu keeps the current namespace in a box, lists your other clusters under **Move this pane to** (with their labels), and says **Only this pane moves. Your kubeconfig file is not changed.** **Apply** rewrites that one pane's own kubeconfig; other panes and your own files stay as they are, and nothing is typed into the pane. It needs the shell at its prompt with nothing running behind it: while a program runs in the pane, or a stopped or background job is left, it keeps the cluster it started with, so Seyal says so and offers **Open New Pane** on the place you chose. If a program starts, or you switch in the shell, while Seyal is reading your clusters, nothing is written and it says so. Where Seyal cannot read the list of running programs it cannot see a background job, and only checks the program in front. It works for a pane that Seyal opened on a context. Namespaces are not read from the cluster: the list shows the ones you used here and you can type any other. An agent cannot move a protected pane to another cluster unless its grant includes protected targets.
- **Label a cluster once.** **Not in release 1.0.0.** **This cluster is** in that menu sets the cluster's environment label (`dev`, `staging`, `prod` or any label you defined) or **No label**. The first time you open a pane on a cluster that has no label, Seyal asks once, for example **Is prod-eu a prod cluster?**, with the labels to choose from and **Not now**; it does not ask again about that cluster in this window. The answer is written once to your configuration file (`[environments.<label>] contexts`, as it is on disk now, keeping your comments and everything else), so every pane on that cluster, including panes running `kubectl exec`, logs and port forwards, and every later session shows it, and it survives a restart. If your file or that label's table has a mistake, Seyal says what and changes nothing. Removing a protected label, or changing it to one that is not protected, asks first, as it does for a host, and an agent cannot do it at all.

**Not in release 1.0.0.** See [choose a namespace and work with its pods](/help/release-status/#kubernetes).

From the CLI and for agents:

| Task | Example |
|---|---|
| List contexts | `seyal --ctl kube.contexts '{}'` |
| Open a pane on a context | `seyal --ctl kube.open_pane '{"context":"staging"}'` |
| Choose the namespace too, in a new tab | `seyal --ctl kube.open_pane '{"context":"staging","namespace":"payments","tab":true}'` |
| Ask which context a pane is on | `seyal --ctl kube.pane_context '{"pane":"PANE_ID"}'` |
| Move one pane to another context or namespace (**Not in release 1.0.0**) | `seyal --ctl kube.pane_set '{"pane":"PANE_ID","context":"staging","namespace":"web"}'` |
| Label a context for every pane (**Not in release 1.0.0**) | `seyal --ctl kube.label_context '{"context":"prod-eu","environment":"prod"}'`, and `"environment":null` removes it (needs a person for a protected label) |

## Pods

Press **Show Pods** on the Kubernetes page, or choose **Pods…** under the `k8s` word, to see the pods of one namespace.

- **What it shows.** The context and namespace at the top, then one row per pod with its name, status, ready containers, restarts, age and node. The status is always written out; the dot only adds colour (green for Running and Completed, amber for Pending and ContainerCreating, red for anything else). The namespace starts as the context's own, or `default`. Type another one in the **Namespace** field.
- **When it asks the cluster.** Only when you press **Show Pods** or **Refresh**. Pods are not loaded before that. There is no timer and nothing refreshes by itself. While a read is under way, and after it failed, one line says so and no pods are listed, so none from an earlier read can be acted on. If the namespace has more pods than are listed, a line under them says how many are not shown. **Refresh** keeps the pod you selected, by its name.
- **Actions on a pod.** **Shell** opens a pane running `kubectl exec -it` in the pod. **Logs** opens a pane that follows the pod's log. **Forward…** asks for ports (`8080:80`, or one port for both) and opens a pane running `kubectl port-forward`. Each names the context and namespace shown, never your current one. A pod with several containers uses kubectl's default container. Return runs the highlighted action in a new tab, and Option+Return (Alt+Return on Linux) in a split to the right.
- **A forward ends with its pane.** Close the pane and the forward is gone. It listens on this machine only (`127.0.0.1`) and shows in `forward.list` as a `kube` forward.

What Seyal does and does not do:

- **Reads only names, locally.** Seyal runs your own `kubectl config view`. That command merges your kubeconfig files, reads only local files, runs no login plugin and never contacts a cluster. Seyal keeps the context, cluster, user and namespace names. It never reads, shows or stores tokens, certificates or login settings. Set the kubectl program and the files in the [Kubernetes settings](/configure/config-reference/#kubernetes).
- **Never changes your kubeconfig.** `kube.open_pane` splits the focused pane, or opens a tab with `"tab":true`. The new shell gets its own `KUBECONFIG`: a small private file that selects the context (and namespace), followed by your own files. Your global current context and your other panes stay as they are. Seyal deletes that file when the pane's session ends. While such a pane is open, a live service handoff returns `busy`; use a cold restart.
- **Says unknown rather than guessing.** `kube.pane_context` answers `open_pane` for a pane that `kube.open_pane` started, while its shell is at its prompt and has reported the pane's own `KUBECONFIG` as above. It answers `process_environment` when one of your `kube.tools` programs (kubectl, k9s, helm, oc by default) is running in front of the pane's shell: Seyal reads that program's context from its environment. Otherwise it answers `unknown`. It looks only when asked, so nothing runs while you are not using it.

A context whose name, cluster name, user name or namespace is longer than 253 bytes is listed with the reason and cannot be opened, so that nothing else is used in its place.

Known limits:

- A shell startup file that sets `KUBECONFIG` replaces the pane's own setting. While a Kubernetes tool runs, `kube.pane_context` reports what that tool actually uses.
- Flags on a single command, such as `--context`, are not read.
- The shell reports `KUBECONFIG` when it shows a prompt. A change made and used within one command line is not seen until the next prompt. In bash older than 4.4 (the `/bin/bash` on macOS), Seyal is not told when a command starts, so after `exec` of another shell the last report still counts.
- The badge follows the program in front of the shell. A plain shell that was not opened with `kube.open_pane` has no badge, even after you run `kubectl` in it, because the next command may use another context.
- Seyal cannot read the environment of another user's programs. On macOS it also cannot read the environment of Apple's own programs. In those cases a pane reports `unknown`, or the context it was opened on.
