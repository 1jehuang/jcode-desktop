//! A submitted steer is a preview until the daemon places it in the turn.
//! Delivery can batch several clients' prompts and precedes the next answer.
use super::*;

impl Panel {
    pub(super) fn remap_prompt_rows(&mut self, map: impl Fn(usize) -> Option<usize>) {
        self.pending_users = self.pending_users.drain(..).filter_map(&map).collect();
        self.accepted_users = self
            .accepted_users
            .drain()
            .filter_map(|(row, at)| Some((map(row)?, at)))
            .collect();
        self.local_echoes.retain(|_, row| {
            let Some(next) = map(*row) else { return false };
            *row = next;
            true
        });
        self.expanded_prompts = self
            .expanded_prompts
            .drain()
            .filter_map(|(row, pinned)| Some((map(row)?, pinned)))
            .collect();
        self.image_pane_selected = self.image_pane_selected.and_then(map);
    }

    pub(crate) fn steer_submitted(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(&row) = self.local_echoes.get(id) else {
            return;
        };
        self.pending_users.retain(|&pending| pending != row);
        self.accepted_users.insert(row, Instant::now());
        // A rapid second send may be acknowledged before the ordinary one.
        // Leave the ID attached to its preview for the later pickup event.
        self.status = "running".into();
        cx.notify();
    }

    pub(crate) fn reject_submission(&mut self, id: &str) {
        if let Some(row) = self.local_echoes.remove(id) {
            self.pending_users.retain(|&pending| pending != row);
        }
    }

    pub(super) fn receive_live_input(&mut self, content: &str, client_ids: &[String]) {
        self.reconnect_response = None;
        self.flush_reasoning();
        self.flush_streaming();

        // A peer can send exactly the same text as our local preview. Only
        // matching IDs authorize replacing rows. Keep each preview's images
        // with the delivered message, even across intervening assistant text.
        let mut rows: Vec<_> = client_ids
            .iter()
            .filter_map(|id| self.local_echoes.remove(id))
            .collect();
        rows.sort_unstable();
        rows.dedup();
        let mut images = Vec::new();
        for row in rows.into_iter().rev() {
            if !matches!(self.items.get(row), Some(Item::User(_))) {
                continue;
            }
            let end = row + 1 + self.items[row+1..].iter().take_while(|item| {
                matches!(item, Item::Image(image) if image.source == jcode_sdk::RenderedImageSource::UserInput)
            }).count();
            images.extend(self.items.drain(row..end).skip(1).rev());
            self.remap_prompt_rows(|index| {
                if index < row {
                    Some(index)
                } else if index < end {
                    None
                } else {
                    Some(index - (end - row))
                }
            });
        }
        self.items.push(Item::User(content.to_owned()));
        self.items.extend(images.into_iter().rev());
    }
}

#[cfg(test)]
#[path = "panel_live_input_tests.rs"]
mod tests;
