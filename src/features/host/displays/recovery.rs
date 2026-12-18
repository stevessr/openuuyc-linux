//! Restore our changes without overwriting later changes by other owners.
use super::*;
use crate::platform::display::recovery as native;

#[derive(Debug, thiserror::Error)]
#[error("显示恢复尚未完成：{0}")]
struct Incomplete(String);

pub(super) fn incomplete(error: impl std::fmt::Display) -> anyhow::Error {
    Incomplete(error.to_string()).into()
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Progress {
    generation: u64,
    attempts: u8,
    not_before: u64,
}
impl Progress {
    fn restart(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.attempts = 0;
        self.not_before = 0;
    }
    fn failed(&mut self, now: u64) {
        self.not_before = now.saturating_add(match self.attempts {
            1 => 1000,
            2 => 3000,
            3 => 5000,
            _ => 0,
        });
    }
}
fn ticks() -> u64 {
    native::ticks()
}

pub(super) fn close_owned(owner: &Arc<Mutex<State>>) -> Result<()> {
    let (path, generation, result) = {
        let _serial = native::Serial::acquire()?;
        let mut state = lock(owner);
        if !state.dirty {
            state.fallback_pin.take();
            return state.cleanup();
        }
        state.journal.retired = true;
        state.journal.recovery.restart();
        state.journal.recovery.attempts = 1;
        state.save()?;
        let result = state.cleanup();
        if result.as_ref().is_err_and(|e| e.is::<Incomplete>()) {
            state.journal.recovery.failed(ticks());
            state.save()?;
        }
        (
            state.path.clone(),
            state.journal.recovery.generation,
            result,
        )
    };
    // Portable sessions have a guard. The resident has no guard process, so
    // its tracked cleanup work owns the same persisted retry budget here.
    let result = if crate::platform::host_service::resident::is_owner()
        && result.as_ref().is_err_and(|e| e.is::<Incomplete>())
    {
        retry(&path, generation)
    } else {
        result
    };
    let mut state = lock(owner);
    state.fallback_pin.take();
    if !path.exists() {
        state.dirty = false;
        state.driver.take();
    }
    result
}

// Read-only convergence after a successful mutation; never replays that mutation.
fn observe<T>(mut read: impl FnMut() -> Result<T>) -> Result<T> {
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    loop {
        match read() {
            Ok(value) => return Ok(value),
            Err(error) if std::time::Instant::now() >= deadline => return Err(incomplete(error)),
            Err(_) => std::thread::sleep(Duration::from_millis(25)),
        }
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(super) struct ModeChange {
    pub identity: String,
    pub before: Option<SavedTarget>,
    pub after: Option<SavedTarget>,
    pub pending: bool,
}
#[cfg(not(windows))]
#[derive(Clone)]
pub(super) struct ModeCheckpoint {
    changes: Option<Vec<ModeChange>>,
    desired: Option<SavedTopology>,
    applied: Option<SavedTopology>,
}

pub(super) fn same_target(a: Option<&SavedTarget>, b: Option<&SavedTarget>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => same_mode(a, b),
        (None, None) => true,
        _ => false,
    }
}

fn record_changes(changes: &mut Vec<ModeChange>, current: &SavedTopology, desired: &SavedTopology) {
    // An external writer ends the old lease, even if a later remote request
    // happens to choose the same mode again.
    changes.retain(|c| {
        same_target(
            current.targets.iter().find(|t| t.identity == c.identity),
            c.after.as_ref(),
        )
    });
    let ids: std::collections::BTreeSet<_> = current
        .targets
        .iter()
        .chain(&desired.targets)
        .map(|t| t.identity.clone())
        .collect();
    for identity in ids {
        let before = current.targets.iter().find(|t| t.identity == identity);
        let after = desired.targets.iter().find(|t| t.identity == identity);
        if same_target(before, after) {
            continue;
        }
        if let Some(change) = changes.iter_mut().find(|c| c.identity == identity) {
            change.after = after.cloned();
            change.pending = true;
        } else {
            changes.push(ModeChange {
                identity,
                before: before.cloned(),
                after: after.cloned(),
                pending: true,
            });
        }
    }
}

fn same_mode(a: &SavedTarget, b: &SavedTarget) -> bool {
    (
        a.width,
        a.height,
        a.left,
        a.top,
        a.rotation,
        a.scan_line_ordering,
    ) == (
        b.width,
        b.height,
        b.left,
        b.top,
        b.rotation,
        b.scan_line_ordering,
    ) && u64::from(a.refresh_numerator) * u64::from(b.refresh_denominator)
        == u64::from(b.refresh_numerator) * u64::from(a.refresh_denominator)
}

/// Restored targets whose wanted mode the server cannot produce at all.
/// 读不到拓扑时不轻率放弃恢复，留给下一次尝试。
#[cfg(not(windows))]
fn unreachable_restore_targets(restore: &SavedTopology, restored: &[String]) -> Vec<String> {
    let Ok(topology) = Topology::query(false) else {
        return Vec::new();
    };
    restored
        .iter()
        .filter(|id| {
            restore
                .targets
                .iter()
                .find(|t| &t.identity == *id)
                .is_some_and(|wanted| !topology.advertises(id, wanted))
        })
        .cloned()
        .collect()
}

fn plan_restore(
    journal: &Journal,
    baseline: &SavedTopology,
    current: &SavedTopology,
    temporary: bool,
) -> (SavedTopology, Vec<String>) {
    let expected = journal.desired.as_ref().or(journal.applied.as_ref());
    let mut restore = SavedTopology::default();
    let mut restored = Vec::new();
    let changes = journal.mode_changes.as_deref();
    for original in &baseline.targets {
        let now = current
            .targets
            .iter()
            .find(|t| t.identity == original.identity);
        let after =
            expected.and_then(|s| s.targets.iter().find(|t| t.identity == original.identity));
        if let Some(changes) = changes {
            let change = changes.iter().find(|c| c.identity == original.identity);
            // A connection-start snapshot alone never grants restoration rights.
            if let Some(change) = change.filter(|c| same_target(now, c.after.as_ref())) {
                restored.push(change.identity.clone());
                let original = if temporary {
                    Some(original)
                } else {
                    change.before.as_ref()
                };
                if let Some(original) = original {
                    restore.targets.push(original.clone());
                }
            } else if let Some(now) = now {
                let mut keep = now.clone();
                keep.source_group = format!("current/{}", keep.source_group);
                restore.targets.push(keep);
            }
            continue;
        }
        // Older recovery records have no exact target ledger. A mode that
        // never differed from its baseline is not an owned modification.
        match (now, after) {
            (Some(now), Some(after)) if same_mode(original, after) => {
                let mut keep = now.clone();
                keep.source_group = format!("current/{}", keep.source_group);
                restore.targets.push(keep);
            }
            (Some(now), Some(after)) if !same_mode(now, after) => {
                let mut keep = now.clone();
                keep.source_group = format!("current/{}", keep.source_group);
                restore.targets.push(keep);
            }
            (None, Some(_)) => (), // The user unplugged/disabled it after our change.
            (None, None) | (Some(_), Some(_)) => {
                restored.push(original.identity.clone());
                restore.targets.push(original.clone());
            }
            (Some(now), None) => {
                let mut keep = now.clone();
                keep.source_group = format!("current/{}", keep.source_group);
                restore.targets.push(keep);
            }
        }
    }
    for now in &current.targets {
        if !baseline.targets.iter().any(|t| t.identity == now.identity)
            && !journal
                .owned
                .iter()
                .any(|o| o.identity.as_deref() == Some(now.identity.as_str()))
        {
            let mut keep = now.clone();
            keep.source_group = format!("current/{}", keep.source_group);
            restore.targets.push(keep);
        }
    }
    (restore, restored)
}

#[cfg(not(windows))]
fn plan_mode_resize(
    current: &SavedTopology,
    identity: &str,
    width: u32,
    height: u32,
) -> Result<SavedTopology> {
    let mut layout = current.clone();
    let index = layout
        .targets
        .iter()
        .position(|target| target.identity == identity)
        .context("显示目标已断开")?;
    let old = layout.targets[index].clone();
    let (dx, dy) = (
        i64::from(width) - i64::from(old.width),
        i64::from(height) - i64::from(old.height),
    );
    let (old_right, old_bottom) = (
        i64::from(old.left) + i64::from(old.width),
        i64::from(old.top) + i64::from(old.height),
    );
    for (other_index, other) in layout.targets.iter_mut().enumerate() {
        if other_index == index {
            continue;
        }
        if i64::from(other.left) >= old_right {
            other.left = i32::try_from(i64::from(other.left) + dx)?;
        }
        if i64::from(other.top) >= old_bottom {
            other.top = i32::try_from(i64::from(other.top) + dy)?;
        }
    }
    layout.targets[index].width = width;
    layout.targets[index].height = height;
    Ok(layout)
}

impl State {
    pub(super) fn restore_layout(
        &mut self,
        baseline: &SavedTopology,
        dpi: &[(String, u32)],
        temporary: bool,
    ) -> Result<Vec<String>> {
        let started = std::time::Instant::now();
        let current = Topology::query(true)
            .and_then(|v| v.snapshot())
            .map_err(incomplete)?;
        let (mut restore, mut restored) = plan_restore(&self.journal, baseline, &current, temporary);
        // A wanted mode the server no longer offers cannot be restored by any
        // number of retries: applying would silently pick the nearest mode, and
        // the verification below would keep the record pending forever,
        // refusing every incoming connection. Give such targets up instead —
        // the current mode stays, and the recovery record can complete.
        #[cfg(not(windows))]
        let give_up = unreachable_restore_targets(&restore, &restored);
        #[cfg(windows)]
        let give_up: Vec<String> = Vec::new();
        if !give_up.is_empty() {
            tracing::warn!(
                targets = ?give_up,
                "recovery target modes are no longer available; keeping the current mode"
            );
            restore.targets.retain(|t| !give_up.contains(&t.identity));
            restored.retain(|id| !give_up.contains(id));
        }
        let unchanged = restore.targets.len() == current.targets.len()
            && restore.targets.iter().all(|a| {
                current
                    .targets
                    .iter()
                    .any(|b| a.identity == b.identity && same_mode(a, b))
            });
        let applied = if !restore.targets.is_empty() && !unchanged {
            restore.apply()
        } else {
            Ok(Vec::new())
        };
        // A failed request grants no ownership over the following snapshot:
        // another application may have changed this target in the meantime.
        let missing = applied.map_err(incomplete)?;
        let actual = observe(|| Topology::query(true).and_then(|v| v.snapshot()))?;
        // An unplugged/unavailable target cannot be claimed indefinitely. The
        // existing fallback policy must still be able to retire our old screens.
        restored.retain(|id| !missing.contains(id));
        if let Some(changes) = &mut self.journal.mode_changes {
            changes.retain(|change| {
                !missing.contains(&change.identity) && !give_up.contains(&change.identity)
            });
        }
        // Carry only targets owned by this attempt forward. A later writer's
        // different mode will no longer match `after` on the next attempt.
        // This also preserves recovery when Windows accepted an adjusted mode.
        if (!unchanged && !restored.is_empty()) || !missing.is_empty() || !give_up.is_empty() {
            let changes = self.journal.mode_changes.get_or_insert_with(Vec::new);
            for id in &restored {
                let observed = actual.targets.iter().find(|t| &t.identity == id).cloned();
                if let Some(change) = changes.iter_mut().find(|c| &c.identity == id) {
                    change.after = observed;
                } else {
                    changes.push(ModeChange {
                        identity: id.clone(),
                        before: baseline.targets.iter().find(|t| &t.identity == id).cloned(),
                        after: observed,
                        pending: true,
                    });
                }
            }
            self.save()?;
        }
        if !missing.is_empty() {
            tracing::warn!(
                targets = missing.len(),
                "unavailable display targets omitted during recovery"
            );
        }
        let verified = restored.iter().all(|id| {
            let wanted = restore.targets.iter().find(|t| &t.identity == id);
            let observed = actual.targets.iter().find(|t| &t.identity == id);
            same_target(wanted, observed)
        });
        if !verified {
            return Err(incomplete("实际显示模式与恢复目标不一致，保留恢复记录"));
        }
        let layout_ms = started.elapsed().as_millis();
        let started = std::time::Instant::now();
        let targets = Topology::query(true)
            .and_then(|v| v.metadata())
            .map_err(incomplete)?;
        for (identity, original) in dpi {
            let expected = self
                .journal
                .desired_dpi
                .iter()
                .chain(&self.journal.applied_dpi)
                .find(|(id, _)| id == identity)
                .map(|(_, v)| *v);
            if let Some(target) = targets.iter().find(|t| &t.identity == identity) {
                if target
                    .dpi
                    .as_ref()
                    .is_some_and(|d| Some(d.current) == expected && d.current != *original)
                {
                    target.set_dpi(*original, || true).map_err(incomplete)?;
                    let actual = observe(current_dpi)?;
                    if let Some((_, value)) = actual.iter().find(|(id, _)| id == identity) {
                        self.journal.desired_dpi.retain(|(id, _)| id != identity);
                        self.journal.applied_dpi.retain(|(id, _)| id != identity);
                        self.journal.applied_dpi.push((identity.clone(), *value));
                        self.save()?;
                        if value != original {
                            return Err(incomplete("实际DPI与恢复目标不一致，保留恢复记录"));
                        }
                    } else {
                        return Err(incomplete("DPI恢复后目标暂不可用"));
                    }
                }
            }
        }
        tracing::debug!(
            layout_ms,
            dpi_ms = started.elapsed().as_millis(),
            "host display layout restored"
        );
        Ok(restored)
    }

    pub(super) fn restore_initial_layout(&mut self) -> Result<()> {
        let baseline = self.journal.baseline.clone();
        let dpi = self.journal.dpi.clone();
        self.restore_layout(&baseline, &dpi, false).map(|_| ())
    }
    pub(super) fn intend_layout(&mut self, layout: &SavedTopology) -> Result<()> {
        let current = Topology::query(true)?.snapshot()?;
        self.save_layout_intent(&current, layout)
    }
    fn save_layout_intent(
        &mut self,
        current: &SavedTopology,
        layout: &SavedTopology,
    ) -> Result<()> {
        if let Some(changes) = self.journal.mode_changes.as_mut() {
            record_changes(changes, current, layout);
            // Targets first seen after connection start still need their actual
            // pre-mutation baseline for explicit layout recovery.
            for change in changes.iter() {
                if let Some(before) = &change.before {
                    if !self
                        .journal
                        .baseline
                        .targets
                        .iter()
                        .any(|t| t.identity == change.identity)
                        && !self
                            .journal
                            .owned
                            .iter()
                            .any(|o| o.identity.as_deref() == Some(change.identity.as_str()))
                    {
                        self.journal.baseline.targets.push(before.clone());
                    }
                }
            }
        }
        self.journal.desired = Some(layout.clone());
        self.save()
    }
    #[cfg(not(windows))]
    pub(super) fn mode_checkpoint(&self) -> ModeCheckpoint {
        ModeCheckpoint {
            changes: self.journal.mode_changes.clone(),
            desired: self.journal.desired.clone(),
            applied: self.journal.applied.clone(),
        }
    }
    #[cfg(not(windows))]
    pub(super) fn restore_mode_checkpoint(&mut self, checkpoint: ModeCheckpoint) -> Result<()> {
        self.journal.mode_changes = checkpoint.changes;
        self.journal.desired = checkpoint.desired;
        self.journal.applied = checkpoint.applied;
        self.save()
    }
    #[cfg(not(windows))]
    pub(super) fn observe_pending_mode(&mut self, observed: &SavedTopology) -> Result<()> {
        if let Some(changes) = self.journal.mode_changes.as_mut() {
            for change in changes.iter_mut().filter(|change| change.pending) {
                let expected = change.after.as_ref();
                let current = observed
                    .targets
                    .iter()
                    .find(|target| target.identity == change.identity);
                if let (Some(expected), Some(current)) = (expected, current)
                    && (
                        expected.width,
                        expected.height,
                        expected.left,
                        expected.top,
                        expected.rotation,
                    ) == (
                        current.width,
                        current.height,
                        current.left,
                        current.top,
                        current.rotation,
                    )
                {
                    change.after = Some(current.clone());
                }
            }
        }
        self.journal.desired = Some(observed.clone());
        self.save()
    }
    #[cfg(not(windows))]
    pub(super) fn rollback_mode_transaction(
        &mut self,
        before: &SavedTopology,
        after: &SavedTopology,
        checkpoint: ModeCheckpoint,
    ) -> Result<()> {
        let mut transaction_changes = Vec::new();
        record_changes(&mut transaction_changes, before, after);
        self.journal.mode_changes = Some(transaction_changes.clone());
        self.journal.desired = Some(after.clone());
        self.save()?;

        match self.restore_layout(before, &[], false) {
            Ok(_) => self.restore_mode_checkpoint(checkpoint),
            Err(error) => {
                let current = Topology::query(true)?.snapshot()?;
                let mut changes = checkpoint.changes.unwrap_or_default();
                changes.retain(|change| {
                    same_target(
                        before
                            .targets
                            .iter()
                            .find(|target| target.identity == change.identity),
                        change.after.as_ref(),
                    )
                });
                for change in transaction_changes {
                    let before_target = before
                        .targets
                        .iter()
                        .find(|target| target.identity == change.identity);
                    let after_target = after
                        .targets
                        .iter()
                        .find(|target| target.identity == change.identity);
                    let current_target = current
                        .targets
                        .iter()
                        .find(|target| target.identity == change.identity);
                    if same_target(current_target, before_target) {
                        continue;
                    }
                    if same_target(current_target, after_target) {
                        if let Some(previous) = changes
                            .iter_mut()
                            .find(|previous| previous.identity == change.identity)
                        {
                            previous.after = current_target.cloned();
                            previous.pending = true;
                        } else {
                            changes.push(ModeChange {
                                identity: change.identity,
                                before: before_target.cloned(),
                                after: current_target.cloned(),
                                pending: true,
                            });
                        }
                    } else {
                        // A partially restored or externally changed output is
                        // no longer ours to move again during session cleanup.
                        changes.retain(|previous| previous.identity != change.identity);
                    }
                }
                self.journal.mode_changes = Some(changes);
                self.journal.desired = Some(current);
                self.journal.applied = checkpoint.applied;
                self.save()?;
                Err(error.context("display-mode rollback failed; recovery intent remains pending"))
            }
        }
    }
    #[cfg(not(windows))]
    pub(super) fn intend_mode(
        &mut self,
        identity: &str,
        width: u32,
        height: u32,
    ) -> Result<SavedTopology> {
        let current = Topology::query(true)?.snapshot()?;
        let layout = plan_mode_resize(&current, identity, width, height)?;
        self.save_layout_intent(&current, &layout)?;
        Ok(current)
    }
    #[cfg(windows)]
    pub(super) fn intend_mode(&mut self, identity: &str, width: u32, height: u32) -> Result<()> {
        let current = Topology::query(true)?.snapshot()?;
        let mut layout = current.clone();
        let target = layout
            .targets
            .iter_mut()
            .find(|target| target.identity == identity)
            .context("显示目标已断开")?;
        target.width = width;
        target.height = height;
        // Compare one snapshot with its one-target edit. A second inventory
        // read must not turn another screen's concurrent game change into ours.
        self.save_layout_intent(&current, &layout)
    }
    pub(super) fn intend_dpi(&mut self, identity: &str, dpi: u32) -> Result<()> {
        if let Some((_, current)) = current_dpi()?.into_iter().find(|(id, _)| id == identity) {
            if !self
                .journal
                .applied_dpi
                .iter()
                .any(|(id, value)| id == identity && *value == current)
            {
                self.journal.dpi.retain(|(id, _)| id != identity);
                self.journal.dpi.push((identity.into(), current));
            }
        }
        self.journal.desired_dpi.retain(|(id, _)| id != identity);
        self.journal.desired_dpi.push((identity.into(), dpi));
        self.save()
    }
}

pub(crate) fn watch(token: &str) -> Result<()> {
    let token = uuid::Uuid::parse_str(token)?.to_string();
    let path = store::root()?
        .join("recovery")
        .join(format!("{token}.json"));
    let journal: Journal = store::read(&path)?.context("显示恢复记录不存在")?;
    ensure!(journal.token == token, "显示恢复标识不匹配");
    let parent = native::parent(journal.owner_pid, journal.owner_birth)?;
    native::ready(&token)?;
    while !native::exited(&parent, 500)? {
        let Some(journal) = store::read::<Journal>(&path)? else {
            return Ok(());
        };
        if journal.retired {
            break;
        }
    }
    let Some(journal) = store::read::<Journal>(&path)? else {
        return Ok(());
    };
    retry(&path, journal.recovery.generation)
}

fn retry(path: &std::path::Path, generation: u64) -> Result<()> {
    while !recover(path, generation)? {
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}
// true means completed or superseded; false means a persisted backoff is pending.
fn recover(path: &std::path::Path, generation: u64) -> Result<bool> {
    let _serial = native::Serial::acquire()?;
    let Some(mut journal) = store::read::<Journal>(path)? else {
        return Ok(true);
    };
    if journal.recovery.generation != generation {
        return Ok(true);
    }
    ensure!(
        journal.retired || !native::owner_alive(journal.owner_pid, journal.owner_birth)?,
        "显示拥有者仍在运行"
    );
    if journal.recovery.attempts >= 4 {
        return Err(incomplete("恢复重试次数已用尽，保留记录"));
    }
    if ticks() < journal.recovery.not_before {
        return Ok(false);
    }
    journal.recovery.attempts += 1;
    let mut state = State {
        journal,
        path: path.into(),
        preferences: Preference::default(),
        has_saved_preferences: false,
        preference_path: None,
        driver: None,
        #[cfg(windows)]
        fallback_pin: fallback::pin().ok().flatten(),
        #[cfg(not(windows))]
        fallback_pin: None,
        render_adapter: None,
        direct_display: None,
        privacy_bitmaps: Default::default(),
        dirty: true,
        restoring: true,
        // 恢复是另一个进程在做 X11 拓扑的回滚，和本进程的虚拟屏租约无关；
        // Linux 上也不会写这份日志，所以这里没有东西要还。
        #[cfg(not(windows))]
        virtual_display: None,
    };
    state.save()?;
    match state.cleanup() {
        Ok(()) => Ok(true),
        Err(error) if error.is::<Incomplete>() => {
            state.journal.recovery.failed(ticks());
            state.save()?;
            tracing::warn!(%error, attempts=state.journal.recovery.attempts, "display recovery remains pending");
            if state.journal.recovery.attempts >= 4 {
                Err(error)
            } else {
                Ok(false)
            }
        }
        Err(error) => Err(error),
    }
}

pub(crate) fn recover_abandoned() -> Result<()> {
    let directory = store::root()?.join("recovery");
    if !directory.exists() {
        return Ok(());
    }
    for entry in std::fs::read_dir(directory)? {
        let path = entry?.path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let generation = {
            let _serial = native::Serial::acquire()?;
            let Some(mut journal) = store::read::<Journal>(&path)? else {
                continue;
            };
            if !journal.retired && native::owner_alive(journal.owner_pid, journal.owner_birth)? {
                continue;
            }
            // A new startup/connection recovery supersedes old delayed work.
            journal.recovery.restart();
            store::write(&path, &journal)?;
            journal.recovery.generation
        };
        // 一条恢复不下来（目标模式已经不存在、服务器拒绝等）不能把后面的记录
        // 和这台机器一起挡住：连接照常进行，记录留给下一次启动或连接再试。
        if let Err(error) = retry(&path, generation) {
            tracing::error!(
                %error,
                path = %path.display(),
                "abandoned display recovery failed; continuing"
            );
        }
    }
    Ok(())
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;

    fn target(identity: &str, left: i32, top: i32, width: u32, height: u32) -> SavedTarget {
        SavedTarget {
            identity: identity.to_owned(),
            source_group: "x11".to_owned(),
            left,
            top,
            width,
            height,
            rotation: 0,
            refresh_numerator: 60,
            refresh_denominator: 1,
            scan_line_ordering: 0,
        }
    }

    fn before_layout() -> SavedTopology {
        SavedTopology {
            targets: vec![
                target("DP-1", 0, 0, 1920, 1080),
                target("DP-2", 1920, 0, 1920, 1080),
                target("DP-3", 0, 1080, 1920, 1080),
                target("DP-4", 1920, 1080, 1920, 1080),
                target("DP-5", 4000, 1000, 1920, 1080),
            ],
        }
    }

    fn journal(before: &SavedTopology, after: &SavedTopology) -> Journal {
        let mut changes = Vec::new();
        record_changes(&mut changes, before, after);
        Journal {
            recovery: Default::default(),
            mode_changes: Some(changes),
            owner_pid: 0,
            owner_birth: 0,
            retired: false,
            token: String::new(),
            baseline: before.clone(),
            dpi: Vec::new(),
            owned: Vec::new(),
            super_baseline: None,
            super_dpi: Vec::new(),
            enhanced_privacy_active: false,
            privacy_baseline: None,
            privacy_dpi: Vec::new(),
            specialized_targets: Vec::new(),
            applied: None,
            desired: Some(after.clone()),
            applied_dpi: Vec::new(),
            desired_dpi: Vec::new(),
        }
    }

    fn geometry(layout: &SavedTopology, identity: &str) -> (i32, i32, u32, u32) {
        let target = layout
            .targets
            .iter()
            .find(|target| target.identity == identity)
            .unwrap();
        (target.left, target.top, target.width, target.height)
    }

    #[test]
    fn failed_resize_restores_every_adjacent_output() {
        let before = before_layout();
        let after = plan_mode_resize(&before, "DP-1", 2560, 1440).unwrap();
        assert_eq!(geometry(&after, "DP-2"), (2560, 0, 1920, 1080));
        assert_eq!(geometry(&after, "DP-3"), (0, 1440, 1920, 1080));
        assert_eq!(geometry(&after, "DP-4"), (2560, 1440, 1920, 1080));
        assert_eq!(geometry(&after, "DP-5"), (4640, 1000, 1920, 1080));

        let (restore, restored) = plan_restore(&journal(&before, &after), &before, &after, false);
        assert_eq!(restored.len(), before.targets.len());
        for original in &before.targets {
            assert_eq!(
                geometry(&restore, &original.identity),
                (original.left, original.top, original.width, original.height,)
            );
        }
    }

    #[test]
    fn recovery_preserves_a_neighbor_changed_by_another_owner() {
        let before = before_layout();
        let after = plan_mode_resize(&before, "DP-1", 2560, 1440).unwrap();
        let mut external = after.clone();
        let neighbor = external
            .targets
            .iter_mut()
            .find(|target| target.identity == "DP-2")
            .unwrap();
        neighbor.width = 3440;

        let (restore, restored) =
            plan_restore(&journal(&before, &after), &before, &external, false);
        assert_eq!(restored.len(), before.targets.len() - 1);
        assert!(!restored.iter().any(|identity| identity == "DP-2"));
        assert_eq!(geometry(&restore, "DP-2"), geometry(&external, "DP-2"));
        for original in before
            .targets
            .iter()
            .filter(|target| target.identity != "DP-2")
        {
            assert_eq!(
                geometry(&restore, &original.identity),
                (original.left, original.top, original.width, original.height,)
            );
        }
    }
}
