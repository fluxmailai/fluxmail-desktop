//! How the composers come and go. A reply rises out of the Reply and Forward buttons under the
//! conversation, its place growing to full height as the messages above make room, and when it
//! closes slides down off the buttons as its place shrinks back to theirs. The new message dialog
//! rises over a backdrop that darkens in, and sinks as the backdrop clears. The message is a web view, which GPUI's opacity doesn't reach, so
//! the composers move and are clipped rather than fade. With Reduce Motion on, they appear and go
//! at once, as GPUI draws an animation's end state then.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, Context, ElementId, Entity, IntoElement, div,
    prelude::*, px,
};

use super::{MailWindow, compose::Composer, toasts::cubic_bezier};

/// How long a composer takes to come in, and to go.
pub(super) const DURATION: Duration = Duration::from_millis(160);
/// How much longer a closing composer stays than its animation takes. The animation starts when
/// the composer is next drawn, a frame or so after it closes, and its last frame must show.
pub(super) const SETTLE: Duration = Duration::from_millis(34);
/// The height of the reply under the conversation.
pub(super) const REPLY_HEIGHT: f32 = 330.;
/// The height of the row of Reply and Forward buttons, which a reply rises from and sinks into.
pub(super) const ACTIONS_HEIGHT: f32 = 59.;

/// Eases out, both as a composer comes in and as it goes, so it moves as soon as it is asked to
/// without creeping over its last few points.
pub(super) fn easing(delta: f32) -> f32 {
    cubic_bezier(0.33, 1., 0.68, 1.)(delta)
}

/// Which composer is going.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Closing {
    Reply,
    Dialog,
}

impl MailWindow {
    /// Keeps `composer`, which has just closed, on screen while it goes, unless Reduce Motion is
    /// on. It takes no input meanwhile. A reply shows only under the conversation it was for.
    pub(super) fn keep_closing(
        &mut self,
        composer: Entity<Composer>,
        which: Closing,
        cx: &mut Context<Self>,
    ) {
        if cx.reduce_motion() {
            return;
        }
        composer.update(cx, |composer, cx| composer.set_closing(cx));
        let id = composer.entity_id();
        match which {
            Closing::Reply => {
                let thread = self.open_summary.as_ref().map(|summary| summary.id.clone());
                self.closing_reply = Some((composer, thread));
            }
            Closing::Dialog => self.closing_composer = Some(composer),
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DURATION + SETTLE).await;
            this.update(cx, |this, cx| {
                let gone = match which {
                    Closing::Reply => this
                        .closing_reply
                        .take_if(|(composer, _)| composer.entity_id() == id)
                        .is_some(),
                    Closing::Dialog => this
                        .closing_composer
                        .take_if(|composer| composer.entity_id() == id)
                        .is_some(),
                };
                if gone {
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// The open reply under the conversation, rising into place when `rises` is set.
    pub(super) fn render_reply_slot(&self, composer: &Entity<Composer>, rises: bool) -> AnyElement {
        let slot = reply_slot(composer);
        if !rises {
            return slot.into_any_element();
        }
        slot.with_animation(
            ElementId::NamedInteger("reply-in".into(), composer.entity_id().as_u64()),
            Animation::new(DURATION).with_easing(easing),
            |slot, delta| slot.h(px(ACTIONS_HEIGHT + (REPLY_HEIGHT - ACTIONS_HEIGHT) * delta)),
        )
        .into_any_element()
    }

    /// A reply that has closed. It slides down off the Reply and Forward buttons, `actions`,
    /// which wait under it where they will be once it has gone, as its place shrinks to theirs.
    pub(super) fn render_closing_reply(
        &self,
        composer: &Entity<Composer>,
        actions: Option<AnyElement>,
    ) -> AnyElement {
        let id = composer.entity_id().as_u64();
        let animation = || Animation::new(DURATION).with_easing(easing);
        let mut slot = div()
            .id(ElementId::NamedInteger("reply-out".into(), id))
            .flex_none()
            .relative()
            .h(px(REPLY_HEIGHT))
            .overflow_hidden();
        if let Some(actions) = actions {
            slot = slot.child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .child(actions),
            );
        }
        slot.child(card(composer).with_animation(
            ElementId::NamedInteger("reply-out-card".into(), id),
            animation(),
            |card, delta| card.top(px(ACTIONS_HEIGHT * delta)),
        ))
        // It takes no input while it goes, nor do the buttons until it has.
        .child(div().absolute().inset_0().occlude())
        .with_animation(
            ElementId::NamedInteger("reply-out-slot".into(), id),
            animation(),
            |slot, delta| slot.h(px(REPLY_HEIGHT - (REPLY_HEIGHT - ACTIONS_HEIGHT) * delta)),
        )
        .into_any_element()
    }
}

/// The reply's place under the conversation. The composer keeps its full height inside it and
/// shows as much as the place has room for, so it rises out of the bottom edge rather than
/// squashing.
fn reply_slot(composer: &Entity<Composer>) -> gpui::Stateful<gpui::Div> {
    div()
        .id(ElementId::NamedInteger(
            "reply-slot".into(),
            composer.entity_id().as_u64(),
        ))
        .flex_none()
        .relative()
        .h(px(REPLY_HEIGHT))
        .overflow_hidden()
        .child(card(composer))
}

/// The composer at its full height, from the top of the reply's place.
fn card(composer: &Entity<Composer>) -> gpui::Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(REPLY_HEIGHT))
        .px(px(12.))
        .pt(px(8.))
        .pb(px(12.))
        .child(composer.clone())
}
