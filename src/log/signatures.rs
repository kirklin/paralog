use std::sync::Arc;
use std::time::Duration;

use gpui::{AnyElement, App, Context, Hsla, IntoElement, Task, div, prelude::*, px};
use rustc_hash::{FxHashMap, FxHashSet};
use ui::{Icon, IconName, Theme, Tooltip};
use vcs::ObjectId;
use vcs::signature::{Signature, Unverified};

use crate::i18n::{fill, t};

/// How long the list rests before the signatures it shows are read.
const QUIET: Duration = Duration::from_millis(300);
/// How many rows above and below those in view have their signatures read with them.
pub const AROUND: usize = 15;

/// The signatures of commits read so far, for the column that shows them, and the commits
/// whose signatures are wanted next.
#[derive(Default)]
pub struct Signatures {
    known: FxHashMap<(usize, ObjectId), Signature>,
    wanted: FxHashSet<(usize, ObjectId)>,
    reading: Option<Task<()>>,
}

impl Signatures {
    pub fn get(&self, repo: usize, id: &ObjectId) -> Option<&Signature> {
        self.known.get(&(repo, *id))
    }

    /// Forgets every signature, as when the history is read again.
    pub fn clear(&mut self) {
        self.known.clear();
        self.wanted.clear();
    }

    /// Asks for the signatures of `commits`; `owner` reads them once the list rests and
    /// redraws.
    pub fn want<V: 'static>(
        &mut self,
        commits: impl IntoIterator<Item = (usize, ObjectId)>,
        repos: &[Arc<vcs::Repo>],
        field: fn(&mut V) -> &mut Signatures,
        cx: &mut Context<V>,
    ) {
        for key in commits {
            if !self.known.contains_key(&key) {
                self.wanted.insert(key);
            }
        }
        if self.wanted.is_empty() || self.reading.is_some() {
            return;
        }
        let repos = repos.to_vec();
        self.reading = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(QUIET).await;
                let Ok(wanted) = this.update(cx, |this, _| std::mem::take(&mut field(this).wanted))
                else {
                    return;
                };
                if wanted.is_empty() {
                    break;
                }
                let repos = repos.clone();
                let read = cx
                    .background_spawn(async move { read_signatures(&repos, wanted) })
                    .await;
                let more = this
                    .update(cx, |this, cx| {
                        let signatures = field(this);
                        signatures.known.extend(read);
                        cx.notify();
                        !signatures.wanted.is_empty()
                    })
                    .unwrap_or(false);
                if !more {
                    break;
                }
            }
            this.update(cx, |this, _| field(this).reading = None).ok();
        }));
    }
}

/// Reads the signatures of `wanted`, repository by repository. A commit Git can't read
/// counts as unsigned.
fn read_signatures(
    repos: &[Arc<vcs::Repo>],
    wanted: FxHashSet<(usize, ObjectId)>,
) -> Vec<((usize, ObjectId), Signature)> {
    let mut by_repo: FxHashMap<usize, Vec<ObjectId>> = FxHashMap::default();
    for (repo, id) in &wanted {
        by_repo.entry(*repo).or_default().push(*id);
    }
    let console = vcs::command::Console::default();
    let mut found = Vec::with_capacity(wanted.len());
    for (repo, ids) in by_repo {
        let Some(state) = repos.get(repo) else {
            continue;
        };
        let read = vcs::signature::read(state, &ids, &console).unwrap_or_default();
        let mut seen: FxHashSet<ObjectId> = FxHashSet::default();
        for (id, signature) in read {
            seen.insert(id);
            found.push(((repo, id), signature));
        }
        found.extend(
            ids.into_iter()
                .filter(|id| !seen.contains(id))
                .map(|id| ((repo, id), Signature::Unsigned)),
        );
    }
    found
}

/// Why a signature isn't trusted, in words.
pub fn reason(reason: Unverified) -> &'static str {
    match reason {
        Unverified::UnknownValidity => t().signature_unknown_validity,
        Unverified::ExpiredSignature => t().signature_expired,
        Unverified::ExpiredKey => t().signature_expired_key,
        Unverified::RevokedKey => t().signature_revoked_key,
        Unverified::CannotVerify => t().signature_cannot_verify,
    }
}

/// The mark, its color and its short description for `signature`; unsigned commits have
/// none.
pub fn presentation(signature: &Signature, theme: &Theme) -> Option<(IconName, Hsla, String)> {
    match signature {
        Signature::Unsigned => None,
        Signature::Verified { .. } => Some((
            IconName::BadgeCheck,
            theme.success_text,
            t().signature_verified.to_owned(),
        )),
        Signature::NotVerified { reason: why, .. } => Some((
            IconName::BadgeAlert,
            theme.warning_text,
            fill(t().signature_not_verified, &[("reason", &reason(*why))]),
        )),
        Signature::Bad { .. } => Some((
            IconName::BadgeX,
            theme.danger_text,
            t().signature_bad.to_owned(),
        )),
    }
}

/// Everything known about `signature`: what it is, who signed and with which key.
pub fn description(signature: &Signature, theme: &Theme) -> String {
    let Some((_, _, summary)) = presentation(signature, theme) else {
        return t().signature_none.to_owned();
    };
    let mut lines = vec![summary];
    match signature {
        Signature::Verified {
            signer,
            fingerprint,
        }
        | Signature::NotVerified {
            signer,
            fingerprint,
            ..
        } => {
            if !fingerprint.is_empty() {
                lines.push(fill(
                    t().signature_fingerprint,
                    &[("fingerprint", fingerprint)],
                ));
            }
            if !signer.is_empty() {
                lines.push(fill(t().signature_signer, &[("signer", signer)]));
            }
        }
        Signature::Bad { signer } if !signer.is_empty() => {
            lines.push(fill(t().signature_signer, &[("signer", signer)]));
        }
        Signature::Bad { .. } | Signature::Unsigned => {}
    }
    lines.join("\n")
}

/// The cell of the signature column for `signature`, empty until it is read and for
/// unsigned commits.
pub fn cell(
    id: impl Into<gpui::ElementId>,
    signature: Option<&Signature>,
    width: gpui::Pixels,
    theme: &Theme,
    _: &App,
) -> AnyElement {
    let shown = signature.and_then(|signature| {
        presentation(signature, theme)
            .map(|(icon, color, _)| (icon, color, description(signature, theme)))
    });
    div()
        .id(id)
        .flex_none()
        .w(width)
        .flex()
        .items_center()
        .justify_center()
        .when_some(shown, |this, (icon, color, text)| {
            this.child(Icon::new(icon).size(px(14.)).text_color(color))
                .tooltip(Tooltip::text(text))
        })
        .into_any_element()
}
