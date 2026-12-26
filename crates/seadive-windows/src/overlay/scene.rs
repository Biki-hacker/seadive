//! Retained scene graph, TTL pruning, and sparse per-monitor spatial clustering.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use seadive_core::{
    AnnotationMode, OverlayAnchor, OverlaySpotlight, Rect, ScreenAnnotation, WindowId,
};

pub(crate) const MAX_LAYERS: usize = 16;
pub(crate) const MAX_SCENE_ITEMS: usize = 96;
pub(crate) const MAX_SURFACE_WINDOWS: usize = 12;
pub(crate) const CLUSTER_MERGE_GAP_PX: i32 = 48;

/// Live item stored inside a retained overlay layer.
#[derive(Debug, Clone)]
pub(crate) struct SceneItem {
    pub id: String,
    pub layer: String,
    pub annotation: ScreenAnnotation,
    pub anchor: OverlayAnchor,
    pub anchor_origin_rect: Option<Rect>,
    pub created_at: Instant,
    pub expires_at: Option<Instant>,
    pub order: u64,
}

/// Complete scene update command sent from the agent/caller into the overlay thread.
#[derive(Debug, Clone, Default)]
pub struct OverlaySceneCommand {
    pub mode: AnnotationMode,
    pub layer: String,
    pub ids: Vec<String>,
    pub items: Vec<ScreenAnnotation>,
    pub clear: bool,
    pub anchor: OverlayAnchor,
    pub anchor_origin_rect: Option<Rect>,
    pub spotlight: Option<OverlaySpotlight>,
    pub ttl_ms: Option<u32>,
}

/// Summary returned by local CPU verification right after rendering a scene update.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OverlayRenderReport {
    pub item_count: usize,
    pub surface_count: usize,
    pub visible_pixels: u64,
    pub bounds: Option<Rect>,
    pub has_spotlight: bool,
}

/// Retained multi-layer scene store owning items, optional spotlight, and expiry state.
#[derive(Debug, Default)]
pub(crate) struct SceneStore {
    items: Vec<SceneItem>,
    pub spotlight: Option<(
        OverlaySpotlight,
        Option<Instant>,
        OverlayAnchor,
        Option<Rect>,
    )>,
    next_seq: u64,
}

impl SceneStore {
    pub(crate) fn clear_all(&mut self) {
        self.items.clear();
        self.spotlight = None;
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.items.is_empty() && self.spotlight.is_none()
    }

    #[cfg(test)]
    pub(crate) fn item_count(&self) -> usize {
        self.items.len()
    }

    pub(crate) fn items(&self) -> &[SceneItem] {
        &self.items
    }

    /// Returns unique window anchors currently tracked by live items or spotlight.
    pub(crate) fn anchored_windows(&self) -> Vec<WindowId> {
        let mut wins = Vec::new();
        for item in &self.items {
            if let OverlayAnchor::Window { window } = item.anchor
                && !wins.contains(&window)
            {
                wins.push(window);
            }
        }
        if let Some((_, _, OverlayAnchor::Window { window }, _)) = self.spotlight
            && !wins.contains(&window)
        {
            wins.push(window);
        }
        wins
    }

    /// Prunes expired items/spotlight; returns `true` when anything was removed.
    pub(crate) fn prune_expired(&mut self, now: Instant) -> bool {
        let before = self.items.len();
        self.items
            .retain(|it| it.expires_at.is_none_or(|e| e > now));
        let mut changed = self.items.len() != before;
        if let Some((_, Some(exp), _, _)) = self.spotlight
            && exp <= now
        {
            self.spotlight = None;
            changed = true;
        }
        changed
    }

    /// Removes all items/spotlight anchored to a closed window; returns `true` if changed.
    pub(crate) fn remove_window(&mut self, window: WindowId) -> bool {
        let before = self.items.len();
        self.items
            .retain(|it| !matches!(it.anchor, OverlayAnchor::Window { window: w } if w == window));
        let mut changed = self.items.len() != before;
        if matches!(
            self.spotlight,
            Some((_, _, OverlayAnchor::Window { window: w }, _)) if w == window
        ) {
            self.spotlight = None;
            changed = true;
        }
        changed
    }

    /// Returns the soonest TTL expiration instant across active items and spotlight.
    pub(crate) fn next_expiry(&self) -> Option<Instant> {
        let mut soonest: Option<Instant> = None;
        for it in &self.items {
            if let Some(exp) = it.expires_at {
                soonest = Some(soonest.map_or(exp, |cur| cur.min(exp)));
            }
        }
        if let Some((_, Some(exp), _, _)) = self.spotlight {
            soonest = Some(soonest.map_or(exp, |cur| cur.min(exp)));
        }
        soonest
    }

    /// Applies a `Replace`, `Upsert`, or `Remove` command with strict layer & item caps.
    pub(crate) fn apply(&mut self, cmd: OverlaySceneCommand, now: Instant) {
        let target_layer = if cmd.layer.trim().is_empty() {
            "default".to_string()
        } else {
            cmd.layer.trim().to_string()
        };

        if cmd.clear && cmd.items.is_empty() && cmd.spotlight.is_none() && cmd.ids.is_empty() {
            if target_layer == "default" {
                self.clear_all();
            } else {
                self.items.retain(|it| it.layer != target_layer);
            }
            return;
        }

        match cmd.mode {
            AnnotationMode::Remove => {
                if cmd.ids.is_empty() {
                    self.items.retain(|it| it.layer != target_layer);
                    if target_layer == "default" {
                        self.spotlight = None;
                    }
                } else {
                    self.items
                        .retain(|it| !(it.layer == target_layer && cmd.ids.contains(&it.id)));
                }
            }
            AnnotationMode::Replace => {
                if cmd.layer.trim().is_empty() || target_layer == "default" {
                    self.items.clear();
                    self.spotlight = None;
                } else {
                    self.items.retain(|it| it.layer != target_layer);
                }
                self.insert_items(cmd, &target_layer, now);
            }
            AnnotationMode::Upsert => {
                if cmd.clear {
                    self.items.retain(|it| it.layer != target_layer);
                    if target_layer == "default" {
                        self.spotlight = None;
                    }
                }
                self.insert_items(cmd, &target_layer, now);
            }
        }
    }

    fn insert_items(&mut self, cmd: OverlaySceneCommand, layer: &str, now: Instant) {
        let layer_exp = cmd
            .ttl_ms
            .map(|ms| now + Duration::from_millis(u64::from(ms)));
        if let Some(sp) = cmd.spotlight {
            self.spotlight = Some((sp, layer_exp, cmd.anchor, cmd.anchor_origin_rect));
        }

        // Enforce layer count cap by evicting oldest layer if needed.
        let mut distinct_layers: HashMap<&str, u64> = HashMap::new();
        for it in &self.items {
            distinct_layers
                .entry(it.layer.as_str())
                .and_modify(|s| *s = (*s).min(it.order))
                .or_insert(it.order);
        }
        if !distinct_layers.contains_key(layer)
            && distinct_layers.len() >= MAX_LAYERS
            && let Some((oldest_layer, _)) = distinct_layers.iter().min_by_key(|(_, ord)| **ord)
        {
            let evict = (*oldest_layer).to_string();
            self.items.retain(|it| it.layer != evict);
        }

        for ann in cmd.items {
            self.next_seq = self.next_seq.saturating_add(1);
            let id = ann
                .id
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| format!("auto_{}", self.next_seq));
            let expires_at = ann
                .ttl_ms
                .map(|ms| now + Duration::from_millis(u64::from(ms)))
                .or(layer_exp);
            let item = SceneItem {
                id: id.clone(),
                layer: layer.to_string(),
                annotation: ann,
                anchor: cmd.anchor,
                anchor_origin_rect: cmd.anchor_origin_rect,
                created_at: now,
                expires_at,
                order: self.next_seq,
            };
            if let Some(pos) = self
                .items
                .iter()
                .position(|existing| existing.layer == layer && existing.id == id)
            {
                self.items[pos] = item;
            } else {
                self.items.push(item);
            }
        }

        // Enforce global item cap by dropping oldest entries first.
        if self.items.len() > MAX_SCENE_ITEMS {
            self.items.sort_by_key(|it| it.order);
            let drop_n = self.items.len() - MAX_SCENE_ITEMS;
            self.items.drain(0..drop_n);
        }

        // Keep deterministic z-index then insertion order.
        self.items
            .sort_by_key(|it| (it.annotation.z_index, it.order));
    }
}

/// Computes the padded bounding box of a screen-space item entry.
#[derive(Debug, Clone)]
pub(crate) struct SurfaceCluster {
    pub bounds: Rect,
    pub item_indices: Vec<usize>,
    pub monitor_dpi: u32,
}

fn expand_rect(a: Rect, b: Rect) -> Rect {
    Rect {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}

fn rects_near_or_overlap(a: Rect, b: Rect, gap: i32) -> bool {
    a.left.saturating_sub(gap) <= b.right
        && a.right.saturating_add(gap) >= b.left
        && a.top.saturating_sub(gap) <= b.bottom
        && a.bottom.saturating_add(gap) >= b.top
}

fn rect_area(r: Rect) -> i64 {
    i64::from(r.width().max(0)) * i64::from(r.height().max(0))
}

/// Groups tight item rectangles into at most `MAX_SURFACE_WINDOWS` sparse clusters so
/// two drawings on opposite ends of a 4K/dual-monitor setup allocate tiny DIBs instead of 66 MB.
pub(crate) fn cluster_item_rects(
    entries: &[(Rect, u32)],
    gap_px: i32,
    max_clusters: usize,
) -> Vec<SurfaceCluster> {
    let mut clusters: Vec<SurfaceCluster> = entries
        .iter()
        .enumerate()
        .map(|(idx, (r, dpi))| SurfaceCluster {
            bounds: *r,
            item_indices: vec![idx],
            monitor_dpi: *dpi,
        })
        .collect();

    // Greedy merge overlapping or nearby clusters sharing the same monitor DPI.
    let mut merged = true;
    while merged {
        merged = false;
        'outer: for i in 0..clusters.len() {
            for j in (i + 1)..clusters.len() {
                if clusters[i].monitor_dpi == clusters[j].monitor_dpi
                    && rects_near_or_overlap(clusters[i].bounds, clusters[j].bounds, gap_px)
                {
                    let b = clusters.swap_remove(j);
                    clusters[i].bounds = expand_rect(clusters[i].bounds, b.bounds);
                    clusters[i].item_indices.extend(b.item_indices);
                    merged = true;
                    break 'outer;
                }
            }
        }
    }

    // If still above the bounded HWND pool, merge the pair with minimal wasted area growth.
    let cap = max_clusters.max(1);
    while clusters.len() > cap {
        let mut best: Option<(usize, usize, i64)> = None;
        for i in 0..clusters.len() {
            for j in (i + 1)..clusters.len() {
                let union = expand_rect(clusters[i].bounds, clusters[j].bounds);
                let waste = rect_area(union)
                    - rect_area(clusters[i].bounds)
                    - rect_area(clusters[j].bounds);
                // Mild preference for same-DPI merges to keep crisp Per-Monitor V2 rendering.
                let dpi_penalty = if clusters[i].monitor_dpi == clusters[j].monitor_dpi {
                    0
                } else {
                    1_000_000
                };
                let score = waste.saturating_add(dpi_penalty);
                if best.is_none_or(|(_, _, bs)| score < bs) {
                    best = Some((i, j, score));
                }
            }
        }
        let Some((i, j, _)) = best else {
            break;
        };
        let b = clusters.swap_remove(j);
        clusters[i].bounds = expand_rect(clusters[i].bounds, b.bounds);
        clusters[i].item_indices.extend(b.item_indices);
    }

    for c in &mut clusters {
        c.item_indices.sort_unstable();
    }
    clusters
}

#[cfg(test)]
mod tests {
    use super::*;
    use seadive_core::{AnnotationShape, ScreenPoint};

    #[test]
    fn sparse_clustering_keeps_distant_shapes_separate_and_merges_neighbors() {
        let entries = vec![
            (
                Rect {
                    left: 20,
                    top: 20,
                    right: 80,
                    bottom: 80,
                },
                96,
            ),
            (
                Rect {
                    left: 100,
                    top: 30,
                    right: 160,
                    bottom: 90,
                },
                96,
            ),
            (
                Rect {
                    left: 3600,
                    top: 2000,
                    right: 3720,
                    bottom: 2100,
                },
                144,
            ),
        ];
        let clusters = cluster_item_rects(&entries, CLUSTER_MERGE_GAP_PX, MAX_SURFACE_WINDOWS);
        assert_eq!(clusters.len(), 2);
        let total_area: i64 = clusters.iter().map(|c| rect_area(c.bounds)).sum();
        assert!(
            total_area < 40_000,
            "expected tiny sparse DIB area, got {total_area}"
        );
    }

    #[test]
    fn scene_store_supports_upsert_remove_and_ttl_expiry() {
        let now = Instant::now();
        let mut store = SceneStore::default();
        store.apply(
            OverlaySceneCommand {
                mode: AnnotationMode::Upsert,
                layer: "hud".to_string(),
                items: vec![
                    ScreenAnnotation {
                        shape: AnnotationShape::Circle,
                        id: Some("a".to_string()),
                        point: Some(ScreenPoint { x: 100, y: 100 }),
                        radius: Some(20),
                        ttl_ms: Some(200),
                        ..Default::default()
                    },
                    ScreenAnnotation {
                        shape: AnnotationShape::Circle,
                        id: Some("b".to_string()),
                        point: Some(ScreenPoint { x: 500, y: 500 }),
                        radius: Some(20),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            now,
        );
        assert_eq!(store.item_count(), 2);

        assert!(store.prune_expired(now + Duration::from_millis(250)));
        assert_eq!(store.item_count(), 1);
        assert_eq!(store.items()[0].id, "b");

        store.apply(
            OverlaySceneCommand {
                mode: AnnotationMode::Remove,
                layer: "hud".to_string(),
                ids: vec!["b".to_string()],
                ..Default::default()
            },
            now,
        );
        assert!(store.is_empty());
    }
}
