use super::{
    acquisition::{self, Acquired},
    cache::Cache,
};
use crate::Engine;
use dolores_core::{plugin_bundles::*, skill_packages::GLOBAL_ROOT, SkillScope};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio_util::sync::CancellationToken;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Request {
    List,
    Inspect {
        ecosystem: Ecosystem,
        source: acquisition::Request,
    },
    Poll {
        id: String,
    },
    Cancel {
        id: String,
    },
    Install {
        token: String,
        installation: Option<String>,
        expected: Option<u32>,
    },
    Activate {
        id: String,
        revision: u32,
        digest: String,
        enabled: bool,
    },
    SetSkill {
        id: String,
        revision: u32,
        name: String,
        enabled: bool,
    },
    ForgetVersion {
        id: String,
        revision: u32,
        digest: String,
    },
    Remove {
        id: String,
        revision: u32,
    },
    Recovery {
        stage: String,
    },
    RemoveRecovery {
        token: String,
    },
}
struct Job {
    id: String,
    session: String,
    scope: SkillScope,
    root: String,
    cancel: CancellationToken,
    progress: Value,
    error: Option<String>,
    review: Option<Review>,
    running: bool,
}
struct Review {
    token: String,
    created: Instant,
    acquired: Acquired,
    catalogue: Vec<Installation>,
}
#[derive(Default)]
pub(crate) struct State {
    job: Option<Job>,
    recovery: Option<(String, String, Instant, super::cache::Recovery)>,
}
impl State {
    pub(crate) fn cancel(&self) {
        if let Some(job) = &self.job {
            job.cancel.cancel();
        }
    }
}
impl Drop for State {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn status(plugin: &Installation) -> &'static str {
    let version = plugin
        .active()
        .unwrap_or_else(|| plugin.versions.last().unwrap());
    let available = version
        .snapshot
        .manifest
        .skills
        .iter()
        .any(|s| !plugin.disabled_skills.contains(&s.name));
    if !available {
        "unavailable"
    } else if !plugin.enabled {
        "installed"
    } else if version
        .snapshot
        .manifest
        .components
        .iter()
        .any(|c| c.support == Support::Unavailable)
    {
        "partial"
    } else {
        "active"
    }
}
fn view(plugin: &Installation) -> Value {
    json!({"installation":plugin,"status":status(plugin),"qualification":"unverified"})
}

impl Engine {
    fn plugin_profile(&self) -> Result<PathBuf, String> {
        self.workspace_directory
            .as_ref()
            .and_then(|p| p.parent())
            .map(PathBuf::from)
            .ok_or("Owned plugin storage is unavailable in this host.".into())
    }
    fn plugin_root(&self, session: &str, scope: SkillScope) -> Result<String, String> {
        match scope {
            SkillScope::Global => Ok(GLOBAL_ROOT.into()),
            SkillScope::Project => self
                .store
                .workspace(session)?
                .root
                .ok_or("Choose a working project or Global plugins.".into()),
        }
    }
    fn plugin_selected(&self, root: &str, id: &str, revision: u32) -> Result<Installation, String> {
        let plugin = self
            .store
            .plugin_installations(root)?
            .into_iter()
            .find(|p| p.id == id)
            .ok_or("Plugin is no longer installed in this scope. Refresh Plugins.")?;
        if plugin.revision != revision {
            return Err("Plugin changed after inspection. Refresh Plugins; your input and retained versions remain.".into());
        }
        Ok(plugin)
    }
    fn collect_plugin_version(&self, cache: &Cache, version: &Version) -> Vec<String> {
        let mut warnings = Vec::new();
        match self.store.plugin_bundle_referenced(&version.snapshot.digest,false){
            Ok(false)=>{if let Err(error)=cache.remove_unreferenced(&version.snapshot){warnings.push(error);}},
            Ok(true)=>warnings.push("Resources are still referenced by another installation or active run and were retained.".into()),
            Err(error)=>warnings.push(error),
        }
        warnings
    }
    pub(crate) fn plugin_bundle_call(
        &self,
        session: &str,
        scope: SkillScope,
        request: Request,
    ) -> Result<Value, String> {
        let root = self.plugin_root(session, scope)?;
        let profile = self.plugin_profile()?;
        match request {
            Request::List => {
                let cache = Cache::open(&profile)?;
                let plugins = self
                    .store
                    .plugin_installations(&root)?
                    .iter()
                    .map(view)
                    .collect::<Vec<_>>();
                Ok(
                    json!({"plugins":plugins,"scope":scope,"recovery":cache.retained_stages()?,"installationOnly":true}),
                )
            }
            Request::Inspect { ecosystem, source } => {
                let catalogue = self.store.plugin_installations(&root)?;
                let id = uuid::Uuid::new_v4().to_string();
                let cancel = CancellationToken::new();
                {
                    let mut state = self
                        .plugin_management
                        .lock()
                        .map_err(|_| "Plugin management is unavailable.")?;
                    if state.job.as_ref().is_some_and(|j| j.running) {
                        return Err("A plugin inspection is already running. Wait or cancel it before choosing another source.".into());
                    }
                    state.job = Some(Job {
                        id: id.clone(),
                        session: session.into(),
                        scope,
                        root,
                        cancel: cancel.clone(),
                        progress: json!({"phase":"preparing","bytes":0}),
                        error: None,
                        review: None,
                        running: true,
                    });
                }
                let state = self.plugin_management.clone();
                let callback = state.clone();
                let job_id = id.clone();
                let progress_id = id.clone();
                self.runtime.spawn(async move {
                    let acquired = acquisition::acquire(
                        &profile,
                        ecosystem,
                        source,
                        cancel,
                        move |progress| {
                            if let Ok(mut state) = callback.lock() {
                                if let Some(job) =
                                    state.job.as_mut().filter(|j| j.id == progress_id)
                                {
                                    job.progress = json!(progress);
                                }
                            }
                        },
                    )
                    .await;
                    if let Ok(mut state) = state.lock() {
                        if let Some(job) = state.job.as_mut().filter(|j| j.id == job_id) {
                            job.running = false;
                            match acquired {
                                Ok(acquired) => {
                                    job.review = Some(Review {
                                        token: uuid::Uuid::new_v4().to_string(),
                                        created: Instant::now(),
                                        acquired,
                                        catalogue,
                                    })
                                }
                                Err(error) => job.error = Some(error),
                            }
                        }
                    }
                });
                Ok(json!({"id":id,"running":true}))
            }
            Request::Cancel { id } => {
                {
                    let state = self
                        .plugin_management
                        .lock()
                        .map_err(|_| "Plugin management is unavailable.")?;
                    let job = state
                        .job
                        .as_ref()
                        .filter(|j| {
                            j.id == id && j.session == session && j.scope == scope && j.root == root
                        })
                        .ok_or("Plugin inspection no longer belongs to this scope.")?;
                    job.cancel.cancel();
                }
                self.plugin_bundle_call(session, scope, Request::Poll { id })
            }
            Request::Poll { id } => {
                let state = self
                    .plugin_management
                    .lock()
                    .map_err(|_| "Plugin management is unavailable.")?;
                let job=state.job.as_ref().filter(|j|j.id==id&&j.session==session&&j.scope==scope&&j.root==root).ok_or("Plugin inspection no longer belongs to this scope. Inspect the chosen source again.")?;
                Ok(
                    json!({"id":job.id,"running":job.running,"progress":job.progress,"error":job.error,
                    "review":job.review.as_ref().map(|r|json!({"token":r.token,"snapshot":r.acquired.inspected.snapshot,"source":r.acquired.source,"stage":r.acquired.stage,"installationOnly":true}))}),
                )
            }
            Request::Install {
                token,
                installation,
                expected,
            } => {
                let mut state = self
                    .plugin_management
                    .lock()
                    .map_err(|_| "Plugin management is unavailable.")?;
                let job = state
                    .job
                    .as_mut()
                    .filter(|j| {
                        j.session == session && j.scope == scope && j.root == root && !j.running
                    })
                    .ok_or("Inspect the plugin source before installing it.")?;
                let review=job.review.as_ref().filter(|r|r.token==token&&r.created.elapsed()<Duration::from_secs(600)).ok_or("Plugin review expired. Inspect the source again; retained installations remain.")?;
                if self.store.plugin_installations(&root)? != review.catalogue {
                    return Err("Plugin catalogue changed after inspection. Inspect this source again before installing; your input remains.".into());
                }
                let mut plugin = if let Some(id) = installation {
                    let revision = expected
                        .ok_or("Choose the reviewed installation revision for this update.")?;
                    self.plugin_selected(&root, &id, revision)?
                } else {
                    if expected.is_some() {
                        return Err("A new plugin cannot have an existing revision.".into());
                    }
                    if review
                        .catalogue
                        .iter()
                        .any(|p| p.namespace == review.acquired.inspected.snapshot.manifest.name)
                    {
                        return Err("Another installation owns this namespace. Choose that plugin's Update action to review this source as an update.".into());
                    }
                    Installation {
                        schema: 1,
                        id: uuid::Uuid::new_v4().to_string(),
                        root: root.clone(),
                        namespace: review.acquired.inspected.snapshot.manifest.name.clone(),
                        ecosystem: review.acquired.inspected.snapshot.manifest.ecosystem,
                        revision: 0,
                        enabled: false,
                        active_digest: None,
                        disabled_skills: Default::default(),
                        versions: vec![],
                    }
                };
                if plugin.namespace != review.acquired.inspected.snapshot.manifest.name
                    || plugin.ecosystem != review.acquired.inspected.snapshot.manifest.ecosystem
                {
                    return Err("Update source has a different namespace or ecosystem. Install it separately.".into());
                }
                if plugin
                    .versions
                    .iter()
                    .any(|v| v.snapshot.digest == review.acquired.inspected.snapshot.digest)
                {
                    return Err("This exact plugin version is already installed. Select it in retained versions to activate or roll back.".into());
                }
                if plugin.versions.len() >= MAX_VERSIONS {
                    return Err("This plugin retains 16 versions. Remove an unused version before installing an update.".into());
                }
                let cache = Cache::open(&profile)?;
                if let Some(bytes) = &review.acquired.archive {
                    let digest = cache.retain_archive(bytes)?;
                    if review.acquired.source.archive_digest.as_ref() != Some(&digest) {
                        return Err(
                            "Reviewed source archive identity changed. Inspect it again.".into(),
                        );
                    }
                }
                cache.publish(&review.acquired.inspected)?;
                plugin.versions.push(Version {
                    snapshot: review.acquired.inspected.snapshot.clone(),
                    source: review.acquired.source.clone(),
                    installed_at: SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs() as i64,
                });
                plugin.revision = plugin
                    .revision
                    .checked_add(1)
                    .ok_or("Plugin revision exhausted.")?;
                self.store.save_plugin_installation(&plugin,expected).map_err(|error|format!("{error} Verified files remain. Retry Install to save the reviewed version."))?;
                job.review = None;
                Ok(view(&plugin))
            }
            Request::Activate {
                id,
                revision,
                digest,
                enabled,
            } => {
                let mut plugin = self.plugin_selected(&root, &id, revision)?;
                let version = plugin
                    .versions
                    .iter()
                    .find(|v| v.snapshot.digest == digest)
                    .ok_or("Choose an exact installed plugin version.")?;
                Cache::open(&profile)?.verify(&version.snapshot)?;
                if enabled && version.snapshot.manifest.skills.is_empty() {
                    return Err("This plugin has no portable skills. Its executable services are unavailable until their compatibility host is qualified.".into());
                }
                plugin.active_digest = Some(digest);
                plugin.enabled = enabled;
                plugin.revision += 1;
                self.store
                    .save_plugin_installation(&plugin, Some(revision))?;
                Ok(view(&plugin))
            }
            Request::SetSkill {
                id,
                revision,
                name,
                enabled,
            } => {
                let mut plugin = self.plugin_selected(&root, &id, revision)?;
                if !plugin
                    .active()
                    .is_some_and(|v| v.snapshot.manifest.skills.iter().any(|s| s.name == name))
                {
                    return Err("Choose a skill in the selected plugin version.".into());
                }
                if enabled {
                    plugin.disabled_skills.remove(&name);
                } else {
                    plugin.disabled_skills.insert(name);
                }
                plugin.revision += 1;
                self.store
                    .save_plugin_installation(&plugin, Some(revision))?;
                Ok(view(&plugin))
            }
            Request::ForgetVersion {
                id,
                revision,
                digest,
            } => {
                let mut plugin = self.plugin_selected(&root, &id, revision)?;
                if plugin.active_digest.as_ref() == Some(&digest) {
                    return Err("Choose another retained version before removing the selected plugin version.".into());
                }
                if plugin.versions.len() == 1 {
                    return Err("Remove the plugin to forget its only installed version.".into());
                }
                let index = plugin
                    .versions
                    .iter()
                    .position(|v| v.snapshot.digest == digest)
                    .ok_or("Plugin version is no longer installed. Refresh Plugins.")?;
                let removed = plugin.versions.remove(index);
                plugin.revision += 1;
                self.store
                    .save_plugin_installation(&plugin, Some(revision))?;
                let warnings = self.collect_plugin_version(&Cache::open(&profile)?, &removed);
                Ok(json!({"plugin":view(&plugin),"warnings":warnings}))
            }
            Request::Remove { id, revision } => {
                let plugin = self.plugin_selected(&root, &id, revision)?;
                self.store.remove_plugin_installation(&id, revision)?;
                let cache = Cache::open(&profile)?;
                let warnings = plugin
                    .versions
                    .iter()
                    .flat_map(|v| self.collect_plugin_version(&cache, v))
                    .collect::<Vec<_>>();
                Ok(json!({"removed":true,"warnings":warnings}))
            }
            Request::Recovery { stage } => {
                let mut state = self
                    .plugin_management
                    .lock()
                    .map_err(|_| "Plugin management is unavailable.")?;
                if state.job.as_ref().is_some_and(|j| j.running) {
                    return Err(
                        "Wait for or cancel the plugin inspection before managing recovery data."
                            .into(),
                    );
                }
                let recovery = Cache::open(&profile)?.review_stage(&stage)?;
                let token = uuid::Uuid::new_v4().to_string();
                state.recovery = Some((token.clone(), root, Instant::now(), recovery.clone()));
                Ok(
                    json!({"token":token,"stage":stage,"inventory":recovery,"status":acquisition::recovery_status(&profile,&stage).ok(),"path":profile.join("plugin-bundles/staging").join(stage)}),
                )
            }
            Request::RemoveRecovery { token } => {
                let mut state = self
                    .plugin_management
                    .lock()
                    .map_err(|_| "Plugin management is unavailable.")?;
                if state.job.as_ref().is_some_and(|j| j.running) {
                    return Err("Wait for or cancel inspection before removing staged data.".into());
                }
                let review = state
                    .recovery
                    .as_ref()
                    .filter(|(saved, scope, time, _)| {
                        saved == &token
                            && scope == &root
                            && time.elapsed() < Duration::from_secs(300)
                    })
                    .ok_or(
                        "Recovery review expired or changed. Inspect the retained attempt again.",
                    )?;
                Cache::open(&profile)?.remove_stage(&review.3)?;
                state.recovery = None;
                Ok(json!({"removed":true}))
            }
        }
    }
}

#[cfg(test)]
mod tests;
