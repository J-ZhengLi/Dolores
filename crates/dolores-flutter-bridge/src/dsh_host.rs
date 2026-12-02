//! Desktop ownership of mounted DSH installations.
use crate::{
    dsh_agent::Port,
    dsh_transport::{
        bundles::{MountPlan, MountedDependency},
        Launch, Request as Callback, Sidecar,
    },
    plugin_bundles::{cache::Cache, host::Request},
    Command, Engine,
};
use dolores_core::{
    channel::{Account, DeliveryOutcome, PendingInput},
    SkillScope,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::Arc,
    time::Duration,
};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

const MAX_MOUNTS: usize = 4;
const STOP_WAIT: Duration = Duration::from_secs(15);

#[derive(Clone)]
enum State {
    Starting,
    Running,
    Finished(Result<(), String>),
}

#[derive(Clone)]
struct Host {
    session: String,
    root: String,
    identity: MountedDependency,
    dependencies: Vec<MountedDependency>,
    cancel: CancellationToken,
    state: watch::Receiver<State>,
}

#[derive(Default)]
pub(super) struct Registry {
    mounts: BTreeMap<String, Host>,
    workers: BTreeMap<String, mpsc::Sender<Work>>,
}

enum Work {
    Start(Box<StartMount>),
    Stop(Vec<String>),
    ChannelTarget {
        installation: String,
        revision: u32,
        target: Value,
        done: tokio::sync::oneshot::Sender<Result<Value, String>>,
    },
}

struct StartMount {
    id: String,
    revision: u32,
    plan: MountPlan,
    dependency_revisions: Vec<(String, u32)>,
    cancel: CancellationToken,
    state: watch::Sender<State>,
    channel: Option<(Account, std::path::PathBuf)>,
}

struct RunningMount<'a> {
    port: Port<'a>,
    revision: u32,
    cancel: CancellationToken,
    state: watch::Sender<State>,
    channel: Option<crate::channel::Connector<'a>>,
    channel_runs: Vec<PendingInput>,
    companion_checked: Option<std::time::Instant>,
}

impl Registry {
    fn dependency_revisions(&self, direct: &[MountedDependency]) -> Vec<(String, u32)> {
        let mut revisions = BTreeMap::new();
        let mut pending: Vec<_> = direct.iter().collect();
        while let Some(dependency) = pending.pop() {
            if revisions
                .insert(dependency.installation.clone(), dependency.revision)
                .is_none()
            {
                if let Some(host) = self.mounts.get(&dependency.installation) {
                    pending.extend(host.dependencies.iter());
                }
            }
        }
        revisions.into_iter().collect()
    }
    fn stop_order(&self, id: &str, visited: &mut BTreeSet<String>, order: &mut Vec<String>) {
        if !visited.insert(id.into()) {
            return;
        }
        for (dependent, host) in &self.mounts {
            if !matches!(*host.state.borrow(), State::Finished(_))
                && host
                    .dependencies
                    .iter()
                    .any(|bound| bound.installation == id)
            {
                self.stop_order(dependent, visited, order);
            }
        }
        order.push(id.into());
    }
}

impl Host {
    fn wait(mut self, engine: &Engine) -> Result<(), String> {
        engine.runtime.block_on(async {
            tokio::time::timeout(STOP_WAIT, async {
                let state = self
                    .state
                    .wait_for(|state| matches!(state, State::Finished(_)))
                    .await
                    .map_err(|_| "The DSH worker ended without a cleanup receipt.".to_owned())?;
                match state.clone() {
                    State::Finished(result) => result,
                    _ => unreachable!(),
                }
            })
            .await
            .map_err(|_| {
                "DSH cleanup timed out. Retry Stop before starting services again.".to_owned()
            })?
        })
    }
}

impl Engine {
    pub(super) fn register_channel_target(
        &self,
        account: &Account,
        id: &str,
        principal: &str,
    ) -> Result<Value, String> {
        let (finished, result) = tokio::sync::oneshot::channel();
        {
            let hosts = self
                .dsh_hosts
                .lock()
                .map_err(|_| "DSH runtime state unavailable.")?;
            let host = hosts
                .mounts
                .get(&account.installation)
                .filter(|host| {
                    !host.cancel.is_cancelled()
                        && host.identity.revision == account.installation_revision
                        && matches!(*host.state.borrow(), State::Running)
                })
                .ok_or("Start the verified channel listener before choosing this destination.")?;
            hosts
                .workers
                .get(&host.session)
                .ok_or("Channel listener is unavailable.")?
                .try_send(Work::ChannelTarget {
                    installation: account.installation.clone(),
                    revision: account.installation_revision,
                    target: json!({"id":id,"openId":principal}),
                    done: finished,
                })
                .map_err(|_| "Channel listener is busy. Refresh and retry.")?;
        }
        self.runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(12), result)
                .await
                .map_err(|_| "Channel listener did not confirm the destination.")?
                .map_err(|_| "Channel listener closed before confirming the destination.")?
        })
    }
    pub(super) fn call_with_dsh(self: &Arc<Self>, command: Command) -> Result<Value, String> {
        match command {
            Command::ChannelSettings { request } => self.channel_settings(request),
            Command::WebPanel { session, request } => self.web_panel_call(&session, request),
            Command::PluginBundles {
                session,
                scope,
                request: Request::StartServices { id, revision },
            } => self.start_dsh_services(&session, scope, &id, revision),
            Command::PluginBundles {
                session,
                scope,
                request: Request::StopServices { id, revision },
            } => {
                let _storage = self
                    .plugin_management
                    .lock()
                    .map_err(|_| "Plugin management is unavailable.")?;
                self.plugin_selected(&self.plugin_root(&session, scope)?, &id, revision)?;
                self.stop_stale_dsh_services(&id)?;
                Ok(json!({"state":"stopped"}))
            }
            Command::Shutdown => {
                self.native_leaving
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                let dsh = self.stop_all_dsh_services();
                self.call(Command::Shutdown)?;
                dsh.map(|()| Value::Null)
            }
            command => self.call(command),
        }
    }

    pub(crate) fn dsh_service_status(&self, id: &str) -> Value {
        let Ok(hosts) = self.dsh_hosts.lock() else {
            return json!({"state":"failed","error":"DSH runtime state is unavailable."});
        };
        match hosts.mounts.get(id).map(|host| host.state.borrow().clone()) {
            Some(State::Starting) => json!({"state":"starting"}),
            Some(State::Running) => json!({"state":"running"}),
            Some(State::Finished(Err(error))) => json!({"state":"failed","error":error}),
            _ => json!({"state":"stopped"}),
        }
    }

    pub(crate) fn stop_stale_dsh_services(&self, id: &str) -> Result<(), String> {
        let mut hosts = self
            .dsh_hosts
            .lock()
            .map_err(|_| "DSH runtime state is unavailable.")?;
        if let Some(host) = hosts.mounts.get(id) {
            if matches!(*host.state.borrow(), State::Finished(_)) {
                hosts.mounts.remove(id);
                hosts.workers.retain(|_, sender| !sender.is_closed());
                return Ok(());
            }
            let session = host.session.clone();
            let mut order = Vec::new();
            hosts.stop_order(id, &mut BTreeSet::new(), &mut order);
            let members: Vec<_> = order
                .iter()
                .filter_map(|id| hosts.mounts.get(id).cloned())
                .collect();
            for host in &members {
                host.cancel.cancel();
            }
            if let Some(worker) = hosts.workers.get(&session) {
                if let Err(mpsc::error::TrySendError::Full(_)) =
                    worker.try_send(Work::Stop(order.clone()))
                {
                    return Err("The DSH worker control queue is full. Retry Stop.".into());
                }
            }
            let mut result = Ok(());
            for (id, member) in order.iter().zip(members) {
                let stopped = member.wait(self);
                if stopped.is_ok() {
                    hosts.mounts.remove(id);
                } else {
                    result = stopped;
                }
            }
            hosts.workers.retain(|_, sender| !sender.is_closed());
            result?;
        }
        Ok(())
    }

    fn stop_all_dsh_services(&self) -> Result<(), String> {
        let hosts = self
            .dsh_hosts
            .lock()
            .map_err(|_| "DSH runtime state is unavailable.")?;
        let ids: Vec<_> = hosts.mounts.keys().cloned().collect();
        for host in hosts.mounts.values() {
            host.cancel.cancel();
        }
        drop(hosts);
        let mut result = Ok(());
        for id in ids {
            if let Err(error) = self.stop_stale_dsh_services(&id) {
                result = Err(error);
            }
        }
        result
    }

    fn start_dsh_services(
        self: &Arc<Self>,
        session: &str,
        scope: SkillScope,
        id: &str,
        revision: u32,
    ) -> Result<Value, String> {
        let _storage = self
            .plugin_management
            .lock()
            .map_err(|_| "Plugin management is unavailable.")?;
        let plugin = self.plugin_selected(&self.plugin_root(session, scope)?, id, revision)?;
        let version = plugin
            .active()
            .filter(|_| plugin.enabled)
            .ok_or("Enable the reviewed plugin version before starting its services.")?;
        let digest = version.snapshot.digest.clone();
        let launch = bundled_launch(self.dsh_runtime.as_deref())?;
        let workspace = self.store.workspace(session)?.root;
        let mut plan =
            MountPlan::prepare(&Cache::open(&self.plugin_profile()?)?, &plugin, &digest)?;
        let channel = self
            .store
            .channel_accounts()?
            .into_iter()
            .find(|account| account.installation == id)
            .map(|account| {
                if !account.enabled {
                    return Err("Enable the channel connector before starting its listener.".into());
                }
                if account.installation_revision != revision {
                    return Err(
                        "Review the connector before using the changed plugin installation.".into(),
                    );
                }
                let home = crate::channel::profile_path(self, &account)?;
                crate::channel::validate_profile(&home, &account)?;
                Ok::<_, String>((account, home))
            })
            .transpose()?;
        let mut hosts = self
            .dsh_hosts
            .lock()
            .map_err(|_| "DSH runtime state is unavailable.")?;
        if hosts
            .mounts
            .get(id)
            .is_some_and(|host| !matches!(*host.state.borrow(), State::Finished(_)))
        {
            return Err(
                "This installation already owns DSH services. Stop them before switching chats."
                    .into(),
            );
        }
        if hosts
            .mounts
            .values()
            .filter(|host| !matches!(*host.state.borrow(), State::Finished(_)))
            .count()
            >= MAX_MOUNTS
        {
            return Err("Stop a running DSH installation before starting another.".into());
        }
        let baseline: Value =
            serde_json::from_slice(include_bytes!("../../../adapters/dsh/baseline.json"))
                .map_err(|_| "Invalid bundled DSH baseline.")?;
        let shared: BTreeSet<_> = baseline["corePackages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| item["name"].as_str())
            .collect();
        let mut selected = BTreeMap::new();
        for dep in &version.snapshot.manifest.dependencies {
            if !matches!(
                dep.kind.as_str(),
                "dependencies" | "optionalDependencies" | "peerDependencies"
            ) || version.snapshot.manifest.dependencies.iter().any(|peer| {
                peer.name == dep.name
                    && peer.kind == "peerDependencies"
                    && shared.contains(peer.name.as_str())
            }) {
                continue;
            }
            if let Some(provider) = hosts
                .mounts
                .values()
                .filter(|host| {
                    host.session == session
                        && (host.root == dolores_core::skill_packages::GLOBAL_ROOT
                            || workspace.as_deref() == Some(host.root.as_str()))
                        && host.identity.installation != id
                        && host.identity.name == dep.name
                        && !host.cancel.is_cancelled()
                        && matches!(*host.state.borrow(), State::Running)
                })
                .max_by_key(|host| host.root != dolores_core::skill_packages::GLOBAL_ROOT)
            {
                selected.insert(dep.name.as_str(), provider.identity.clone());
            }
        }
        plan.dependencies = selected.into_values().collect();
        Port::new(self, id.into(), revision, session.into(), session.into())?;
        let (state, observation) = watch::channel(State::Starting);
        let cancel = CancellationToken::new();
        let dependencies = plan.dependencies.clone();
        let dependency_revisions = hosts.dependency_revisions(&dependencies);
        hosts.workers.retain(|_, sender| !sender.is_closed());
        let existing = hosts
            .workers
            .get(session)
            .filter(|sender| !sender.is_closed())
            .filter(|_| {
                hosts.mounts.values().any(|host| {
                    host.session == session && !matches!(*host.state.borrow(), State::Finished(_))
                })
            });
        let sender = if let Some(sender) = existing {
            sender.clone()
        } else {
            let (sender, receiver) = mpsc::channel(2 * MAX_MOUNTS);
            let engine = Arc::clone(self);
            let chat = session.to_owned();
            self.runtime.spawn(async move {
                supervise(&engine, chat, launch, receiver).await;
            });
            hosts.workers.insert(session.into(), sender.clone());
            sender
        };
        sender
            .try_send(Work::Start(Box::new(StartMount {
                id: id.into(),
                revision,
                plan,
                dependency_revisions,
                cancel: cancel.clone(),
                state,
                channel,
            })))
            .map_err(|_| "The DSH worker is unavailable. Retry Start services.")?;
        hosts.mounts.insert(
            id.into(),
            Host {
                session: session.into(),
                root: plugin.root,
                identity: MountedDependency {
                    name: plugin.namespace,
                    installation: id.into(),
                    revision,
                    digest,
                },
                dependencies,
                cancel,
                state: observation,
            },
        );
        Ok(json!({"state":"starting"}))
    }
}

fn bundled_launch(directory: Option<&Path>) -> Result<Launch, String> {
    let directory = directory
        .and_then(|path| path.canonicalize().ok())
        .ok_or("This desktop build has no bundled DSH runtime.")?;
    let runtime = directory.join("node.exe");
    let entrypoint = directory.join("runtime/broker.mjs");
    if !runtime.is_file() || !entrypoint.is_file() || !directory.join("DEPENDENCIES.json").is_file()
    {
        return Err("The bundled DSH runtime is incomplete. Use a complete desktop build.".into());
    }
    Ok(Launch {
        runtime,
        directory,
        entrypoint,
        capabilities: vec![
            "native.agent".into(),
            "native.storage.apply".into(),
            "native.model.request".into(),
            "native.model.primary".into(),
            "native.session.read".into(),
            "native.channel".into(),
        ],
        required: vec![
            "host.mount".into(),
            "host.unmount".into(),
            "host.prompt".into(),
            "host.prompt.admit".into(),
            "host.compaction.policy".into(),
            "host.model.stream".into(),
            "host.tool".into(),
        ],
    })
}

fn dispatch(active: &BTreeMap<String, RunningMount<'_>>, request: Callback) {
    if let Some(mount) = active
        .values()
        .find(|mount| mount.port.owns_callback(&request.payload))
    {
        if request.method.starts_with("native.channel.") {
            let result = mount
                .port
                .current()
                .and_then(|_| {
                    mount
                        .channel
                        .as_ref()
                        .ok_or_else(|| "This mount has no channel connector.".to_owned())
                })
                .and_then(|channel| {
                    channel.service(&request.method, &request.payload, &request.cancel)
                });
            request.respond(Ok(match result {
                Ok(value) => json!({"ok":true,"value":value}),
                Err(error) => json!({"ok":false,"error":error}),
            }));
        } else {
            mount.port.answer(request);
        }
    } else {
        request.respond(Ok(
            json!({"ok":false,"error":"The native owner did not grant this DSH callback."}),
        ));
    }
}

async fn exchange(
    sidecar: &mut Sidecar,
    active: &BTreeMap<String, RunningMount<'_>>,
    method: &str,
    payload: Value,
    timeout: Duration,
) -> Result<Value, String> {
    let client = sidecar.client();
    let cancel = payload["installation"]
        .as_str()
        .and_then(|id| active.get(id))
        .filter(|_| method != "host.unmount")
        .map_or_else(CancellationToken::new, |mount| mount.cancel.child_token());
    let request = client.call_with_deadline(method, payload, cancel.clone(), timeout);
    tokio::pin!(request);
    let limit = tokio::time::sleep(timeout);
    tokio::pin!(limit);
    loop {
        tokio::select! {
            biased;
            result = &mut request => return result,
            _ = cancel.cancelled() => return Err("DSH mount operation was stopped.".into()),
            _ = &mut limit => return Err("The DSH worker did not confirm the mount change in time.".into()),
            callback = sidecar.next_request() => match callback {
                Some(callback) => dispatch(active, callback),
                None => return Err("The DSH worker disconnected during a mount change.".into()),
            },
        }
    }
}

async fn pump_channels(sidecar: &mut Sidecar, mounts: &mut BTreeMap<String, RunningMount<'_>>) {
    let mut sending = None;
    let mut initiative = None;
    for (installation, mount) in mounts.iter_mut() {
        let Some(channel) = &mount.channel else {
            continue;
        };
        if mount.cancel.is_cancelled() || mount.port.current().is_err() {
            for input in mount.channel_runs.drain(..) {
                channel.stop(&input);
            }
            continue;
        }
        mount.channel_runs.retain(|input| {
            let Ok(result) = channel.poll(input) else {
                return false;
            };
            result["events"]
                .as_array()
                .is_some_and(|events| !events.iter().any(|event| event["type"] == "done"))
        });
        if mount.channel_runs.len() < 6 {
            if let Ok(Some(input)) = channel.next_input() {
                if channel.start(&input).is_ok() {
                    mount.channel_runs.push(input);
                }
            }
        }
        if sending.is_none() {
            if let Ok(Some(attempt)) = channel.claim_delivery() {
                sending = Some((installation.clone(), mount.revision, attempt));
            }
        }
        if initiative.is_none()
            && mount
                .companion_checked
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(60))
        {
            mount.companion_checked = Some(std::time::Instant::now());
            if let Ok(Some(route)) = channel.due_companion() {
                initiative = Some((installation.clone(), mount.revision, route));
            }
        }
    }
    if let Some((installation, revision, route)) = initiative {
        let status = exchange(
            sidecar,
            mounts,
            "host.channel.status",
            json!({"installation":installation,"revision":revision}),
            Duration::from_secs(6),
        )
        .await;
        if status.is_ok_and(|status| status["available"] == true) {
            if let Some(channel) = mounts[&installation].channel.as_ref() {
                let _ = channel.companion_tick(route);
            }
        }
    }
    let Some((installation, revision, attempt)) = sending else {
        return;
    };
    let mut delivery = serde_json::to_value(&attempt.intent.destination).unwrap_or(Value::Null);
    delivery["text"] = json!(attempt.intent.text);
    let outcome = exchange(
        sidecar,
        mounts,
        "host.channel.deliver",
        json!({"installation":installation,"revision":revision,"delivery":delivery,
               "attempt":{"id":attempt.intent.id,"sequence":attempt.sequence}}),
        Duration::from_secs(6),
    )
    .await
    .ok()
    .and_then(|reply| serde_json::from_value::<DeliveryOutcome>(reply).ok())
    .unwrap_or_else(|| DeliveryOutcome::Uncertain {
        reason: "connector-result-unknown".into(),
    });
    if let Some(channel) = mounts[&installation].channel.as_ref() {
        let _ = channel.settle_delivery(&attempt, &outcome);
    }
}

fn settle_queued(receiver: &mut mpsc::Receiver<Work>, error: String) {
    receiver.close();
    while let Ok(work) = receiver.try_recv() {
        if let Work::Start(mount) = work {
            let result = if mount.cancel.is_cancelled() {
                Ok(())
            } else {
                Err(error.clone())
            };
            let _ = mount.state.send(State::Finished(result));
        }
    }
}

async fn supervise(
    engine: &Engine,
    session: String,
    launch: Launch,
    mut receiver: mpsc::Receiver<Work>,
) {
    let mut sidecar = match Sidecar::launch(launch, CancellationToken::new()).await {
        Ok(sidecar) => sidecar,
        Err(error) => return settle_queued(&mut receiver, error),
    };
    let mut active = BTreeMap::new();
    let mut finished = Vec::<(watch::Sender<State>, Result<(), String>)>::new();
    let mut channel_tick = tokio::time::interval(Duration::from_millis(250));
    channel_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let result: Result<(), String> = 'worker: loop {
        // The final receipt is sent after the job tree has closed. Intermediate
        // mount receipts leave unrelated installations on the same worker live.
        if active.is_empty() && !finished.is_empty() && receiver.is_empty() {
            receiver.close();
            break Ok(());
        }
        for (state, result) in finished.drain(..) {
            let _ = state.send(State::Finished(result));
        }
        let work = tokio::select! {
            biased;
            work = receiver.recv() => match work {
                Some(work) => work,
                None => break Ok(()),
            },
            request = sidecar.next_request() => {
                let Some(request) = request else {
                    break Err("The DSH runtime disconnected. Inspect saved work before restarting services.".into());
                };
                dispatch(&active, request);
                continue;
            }
            _ = channel_tick.tick(), if active.values().any(|mount: &RunningMount<'_>| mount.channel.is_some()) => {
                pump_channels(&mut sidecar, &mut active).await;
                continue;
            }
        };
        match work {
            Work::Start(start) => {
                let StartMount {
                    id,
                    revision,
                    plan,
                    dependency_revisions,
                    cancel,
                    state,
                    channel,
                } = *start;
                if cancel.is_cancelled() {
                    finished.push((state, Ok(())));
                    continue;
                }
                let mut port = match Port::new(
                    engine,
                    id.clone(),
                    revision,
                    session.clone(),
                    session.clone(),
                ) {
                    Ok(port) => port,
                    Err(error) => {
                        finished.push((state, Err(error)));
                        continue;
                    }
                };
                port.bind_lifetime(cancel.clone());
                port.bind_prompt_client(sidecar.client());
                if let Err(error) = port.bind_dependencies(dependency_revisions) {
                    finished.push((state, Err(error)));
                    continue;
                }
                let mut payload = match serde_json::to_value(plan) {
                    Ok(payload) => payload,
                    Err(_) => {
                        finished.push((state, Err("Could not encode DSH mount.".into())));
                        continue;
                    }
                };
                payload["authority"] = port.mount_authority();
                let timeout = if channel.is_some() {
                    Duration::from_secs(40)
                } else {
                    Duration::from_secs(5)
                };
                if let Some((account, home)) = &channel {
                    payload["channel"] = json!({"account":account,"home":home});
                }
                let channel = channel.map(|(account, _)| {
                    crate::channel::Connector::new(engine, account, cancel.clone())
                });
                active.insert(
                    id.clone(),
                    RunningMount {
                        port,
                        revision,
                        cancel,
                        state,
                        channel,
                        channel_runs: vec![],
                        companion_checked: None,
                    },
                );
                match exchange(&mut sidecar, &active, "host.mount", payload, timeout).await {
                    Ok(reply) if reply["status"] == "mounted" => {
                        let _ = active[&id].state.send(State::Running);
                    }
                    Ok(reply) => {
                        let mount = active.remove(&id).unwrap();
                        let error = reply["reason"]
                            .as_str()
                            .unwrap_or("DSH bundle could not start.");
                        finished.push((mount.state, Err(error.into())));
                    }
                    Err(error) => break Err(error),
                }
            }
            Work::Stop(order) => {
                for installation in order {
                    let Some(mount) = active.get(&installation) else {
                        continue;
                    };
                    if let Some(channel) = mount.channel.as_ref() {
                        for input in &mount.channel_runs {
                            channel.stop(input);
                        }
                    }
                    let payload = json!({"installation":installation,"revision":mount.revision});
                    match exchange(
                        &mut sidecar,
                        &active,
                        "host.unmount",
                        payload,
                        Duration::from_secs(2),
                    )
                    .await
                    {
                        Ok(reply) if reply["status"] == "unmounted" => {
                            let mount = active.remove(&installation).unwrap();
                            // Drop the port before telling the caller its authority has ended.
                            drop(mount.port);
                            finished.push((mount.state, Ok(())));
                        }
                        Ok(reply) => {
                            break 'worker Err(reply["reason"]
                                .as_str()
                                .unwrap_or("The DSH worker refused to release a mount.")
                                .into())
                        }
                        Err(error) => break 'worker Err(error),
                    }
                }
            }
            Work::ChannelTarget {
                installation,
                revision,
                target,
                done,
            } => {
                let running = active.get(&installation).is_some_and(|mount| {
                    mount.channel.is_some()
                        && mount.revision == revision
                        && mount.port.current().is_ok()
                });
                let result = if running {
                    exchange(
                        &mut sidecar,
                        &active,
                        "host.channel.target",
                        json!({"installation":installation,"revision":revision,"target":target}),
                        Duration::from_secs(6),
                    )
                    .await
                } else {
                    Err("The channel listener no longer owns this account.".into())
                };
                let _ = done.send(result);
            }
        }
    };
    receiver.close();
    for mount in active.values() {
        mount.cancel.cancel();
        if let Some(channel) = mount.channel.as_ref() {
            for input in &mount.channel_runs {
                channel.stop(input);
            }
        }
    }
    let cleanup = sidecar.shutdown().await.and_then(|exit| {
        if exit.cleanup_complete {
            Ok(())
        } else {
            Err("The DSH runtime did not confirm process-tree cleanup.".into())
        }
    });
    for (_, mount) in active {
        drop(mount.port);
        let stopped = cleanup.clone().and(result.clone());
        let _ = mount.state.send(State::Finished(stopped));
    }
    for (state, result) in finished {
        let _ = state.send(State::Finished(cleanup.clone().and(result)));
    }
    settle_queued(
        &mut receiver,
        "The DSH worker stopped before mounting this installation. Retry Start services.".into(),
    );
}
