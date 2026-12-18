use super::{BakedModel, BakedQuad, Face, RenderLayer};
use crate::assets::{open_zip, Layers};
use crate::report::{Report, Warning};
use rayon::prelude::*;
use rustc_hash::FxHashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

type BakeSlot = Arc<std::sync::OnceLock<Arc<BakedModel>>>;
type BakeMap = FxHashMap<(String, u64), BakeSlot>;

fn model_properties(state: &str) -> std::collections::BTreeMap<String, String> {
    let mut props = crate::blockstate::properties(state);
    let base = crate::blockstate::base_id(state);
    let name = base.trim_start_matches("minecraft:");
    let defaults: &[(&str, &str)] = if name.ends_with("_stairs") {
        &[
            ("facing", "north"),
            ("half", "bottom"),
            ("shape", "straight"),
        ]
    } else if name == "grass_block" {
        &[("snowy", "false")]
    } else if name.ends_with("_hanging_sign") && !name.ends_with("_wall_hanging_sign") {
        &[("attached", "false"), ("rotation", "0")]
    } else if name.ends_with("_wall") {
        &[("up", "true")]
    } else {
        &[]
    };
    for &(key, value) in defaults {
        if !props.contains_key(key) {
            props.insert(key.to_owned(), value.to_owned());
        }
    }
    let fill_from_info = |props: &mut std::collections::BTreeMap<String, String>,
                          info: &crate::registry::BlockInfo| {
        for (key, values) in &info.properties {
            if !props.contains_key(key) {
                if let Some(first) = values.first() {
                    let value = if key == "axis" && values.iter().any(|v| v == "y") {
                        "y"
                    } else {
                        first.as_str()
                    };
                    props.insert(key.clone(), value.to_owned());
                }
            }
        }
    };
    if let Some(info) = crate::registry::BlockRegistry::bundled().get(base) {
        fill_from_info(&mut props, info);
    } else if let Some(block) = crate::catalog::active().get(base) {
        fill_from_info(&mut props, &block.info);
    }
    props
}

/// Lazily baked client models, shared between world and render workers.
pub struct BakedCache {
    layers: Mutex<Layers>,
    report: Arc<dyn Report + Send + Sync>,
    baked: RwLock<BakeMap>,
    seed_periods: RwLock<FxHashMap<String, Option<u64>>>,
    block_models: RwLock<FxHashMap<String, bool>>,
    entities: RwLock<BakeMap>,
    dynamic: crate::entity_model::dynamic::DynamicTextures,
    sign_font: std::sync::OnceLock<crate::entity_model::sign::Font>,
    warned: Mutex<std::collections::HashSet<String>>,
    warned_entity_textures: Mutex<std::collections::HashSet<String>>,
    colors: RwLock<FxHashMap<String, Option<[u8; 4]>>>,
    linear_colors: RwLock<FxHashMap<String, Option<(glam::Vec3, f32)>>>,
    alpha_layers: RwLock<FxHashMap<String, RenderLayer>>,
    bake_count: std::sync::atomic::AtomicUsize,
}

impl std::fmt::Debug for BakedCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BakedCache")
            .field(
                "entries",
                &self.baked.read().map(|m| m.len()).unwrap_or_default(),
            )
            .finish_non_exhaustive()
    }
}

impl BakedCache {
    pub fn new(
        jars: &[PathBuf],
        packs: &[PathBuf],
        report: Arc<dyn Report + Send + Sync>,
    ) -> crate::Result<Self> {
        let layers = packs
            .iter()
            .chain(jars)
            .map(|p| open_zip(p))
            .collect::<crate::Result<Vec<_>>>()?;
        Ok(Self {
            layers: Mutex::new(Layers(layers)),
            report,
            baked: RwLock::new(FxHashMap::default()),
            seed_periods: RwLock::new(FxHashMap::default()),
            block_models: RwLock::new(FxHashMap::default()),
            entities: RwLock::new(FxHashMap::default()),
            dynamic: Default::default(),
            sign_font: Default::default(),
            warned: Mutex::new(std::collections::HashSet::new()),
            warned_entity_textures: Mutex::new(std::collections::HashSet::new()),
            colors: RwLock::new(FxHashMap::default()),
            linear_colors: RwLock::new(FxHashMap::default()),
            alpha_layers: RwLock::new(FxHashMap::default()),
            bake_count: std::sync::atomic::AtomicUsize::new(0),
        })
    }

    pub fn get(&self, state: &str, seed: u64) -> Arc<BakedModel> {
        if seed == 0
            && matches!(
                crate::entity_model::entity_kind(state),
                Some(
                    crate::entity_model::EntityKind::Sign
                        | crate::entity_model::EntityKind::HangingSign
                        | crate::entity_model::EntityKind::Banner
                        | crate::entity_model::EntityKind::Skull
                        | crate::entity_model::EntityKind::DecoratedPot
                )
            )
            && !self.has_block_model(state)
        {
            return self.get_entity(state, &Default::default());
        }
        let seed = self.seed_period(state).map_or(seed, |period| seed % period);
        let key = (state.to_string(), seed);
        let existing = {
            self.baked
                .read()
                .expect("baked cache lock poisoned")
                .get(&key)
                .cloned()
        };
        let slot = if let Some(found) = existing {
            found
        } else {
            let mut cache = self.baked.write().expect("baked cache lock poisoned");
            Arc::clone(
                cache
                    .entry(key)
                    .or_insert_with(|| Arc::new(std::sync::OnceLock::new())),
            )
        };
        Arc::clone(slot.get_or_init(|| Arc::new(self.bake(state, seed))))
    }

    fn seed_period(&self, state: &str) -> Option<u64> {
        if let Some(&period) = self.seed_periods.read().unwrap().get(state) {
            return period;
        }
        let id = crate::blockstate::base_id(state);
        let name = id.strip_prefix("minecraft:").unwrap_or(id);
        let path = format!("assets/minecraft/blockstates/{name}.json");
        let blockstate = self
            .layers
            .lock()
            .unwrap()
            .read(&path)
            .and_then(|bytes| serde_json::from_slice::<super::json::BlockState>(&bytes).ok());
        let mut period = Some(1u64);
        if let Some(blockstate) = blockstate {
            let choices = blockstate
                .variants
                .values()
                .chain(blockstate.multipart.iter().map(|part| &part.apply));
            for choice in choices {
                let total = match choice {
                    super::json::Choices::One(c) => u64::from(c.weight),
                    super::json::Choices::Many(items) => {
                        items.iter().map(|c| u64::from(c.weight)).sum()
                    }
                }
                .max(1);
                period = period.and_then(|p| {
                    let (mut a, mut b) = (p, total);
                    while b != 0 {
                        (a, b) = (b, a % b);
                    }
                    (p / a).checked_mul(total)
                });
            }
        }
        *self
            .seed_periods
            .write()
            .unwrap()
            .entry(state.to_string())
            .or_insert(period)
    }

    /// Loads a native-size texture from the active resource layers or dynamic cache.
    pub fn texture_image(&self, texture: &str) -> Option<Arc<image::RgbaImage>> {
        if texture.starts_with("cantera:dyn/") {
            return self.dynamic.get(texture);
        }
        let (namespace, name) = texture.split_once(':').unwrap_or(("minecraft", texture));
        let path = format!("assets/{namespace}/textures/{name}.png");
        let bytes = self.layers.lock().unwrap().read(&path)?;
        Some(Arc::new(image::load_from_memory(&bytes).ok()?.to_rgba8()))
    }

    /// Average sRGB texture color and coverage, respecting resource-pack priority.
    pub fn texture_color(&self, texture: &str) -> Option<[u8; 4]> {
        if let Some(color) = self.colors.read().unwrap().get(texture) {
            return *color;
        }
        let (namespace, name) = texture.split_once(':').unwrap_or(("minecraft", texture));
        let path = format!("assets/{namespace}/textures/{name}.png");
        let bytes = self.layers.lock().unwrap().read(&path);
        let color = bytes
            .and_then(|b| image::load_from_memory(&b).ok())
            .and_then(|img| {
                let img = img.to_rgba8();
                let mut sums = [0u64; 4];
                let mut visible = 0u64;
                let total = u64::from(img.width()) * u64::from(img.height());
                for p in img.pixels() {
                    sums[3] += u64::from(p[3]);
                    if p[3] != 0 {
                        visible += 1;
                        for i in 0..3 {
                            sums[i] += u64::from(p[i]);
                        }
                    }
                }
                if visible == 0 || total == 0 {
                    None
                } else {
                    Some([
                        (sums[0] / visible) as u8,
                        (sums[1] / visible) as u8,
                        (sums[2] / visible) as u8,
                        (sums[3] / total) as u8,
                    ])
                }
            });
        self.colors
            .write()
            .unwrap()
            .insert(texture.to_owned(), color);
        color
    }

    /// Linear RGB mean weighted by source alpha, plus mean alpha coverage.
    pub fn texture_linear_color(&self, texture: &str) -> Option<(glam::Vec3, f32)> {
        if let Some(color) = self.linear_colors.read().unwrap().get(texture) {
            return *color;
        }
        let (namespace, name) = texture.split_once(':').unwrap_or(("minecraft", texture));
        let path = format!("assets/{namespace}/textures/{name}.png");
        let measured = self
            .layers
            .lock()
            .unwrap()
            .read(&path)
            .and_then(|bytes| image::load_from_memory(&bytes).ok())
            .and_then(|img| {
                let img = img.to_rgba8();
                let width = img.width();
                let rows = img.height().min(width);
                let total = u64::from(width) * u64::from(rows);
                if total == 0 {
                    return None;
                }
                let mut rgb = glam::Vec3::ZERO;
                let mut alpha_sum = 0.0f32;
                for y in 0..rows {
                    for x in 0..width {
                        let p = img.get_pixel(x, y).0;
                        let alpha = p[3] as f32 / 255.0;
                        alpha_sum += alpha;
                        rgb += glam::Vec3::new(
                            crate::color::srgb8_to_linear(p[0]),
                            crate::color::srgb8_to_linear(p[1]),
                            crate::color::srgb8_to_linear(p[2]),
                        ) * alpha;
                    }
                }
                (alpha_sum > 0.0).then_some((rgb / alpha_sum, alpha_sum / total as f32))
            });
        self.linear_colors
            .write()
            .unwrap()
            .insert(texture.to_owned(), measured);
        measured
    }

    pub fn dynamic(&self) -> &crate::entity_model::dynamic::DynamicTextures {
        &self.dynamic
    }

    pub fn get_entity(
        &self,
        state: &str,
        data: &crate::entity_model::EntityData,
    ) -> Arc<BakedModel> {
        if matches!(
            crate::entity_model::entity_kind(state),
            Some(
                crate::entity_model::EntityKind::Chest
                    | crate::entity_model::EntityKind::Bed
                    | crate::entity_model::EntityKind::Skull
                    | crate::entity_model::EntityKind::Banner
                    | crate::entity_model::EntityKind::Shulker
                    | crate::entity_model::EntityKind::Bell
                    | crate::entity_model::EntityKind::DecoratedPot
            )
        ) && self.has_block_model(state)
        {
            return self.get(state, 0);
        }
        let baked = self.get_entity_model(state, data);
        let mut model = baked.as_ref().clone();
        let has_catalog = !self
            .layers
            .lock()
            .expect("model layers lock poisoned")
            .0
            .is_empty();
        let missing = has_catalog
            .then(|| {
                crate::entity_model::missing_texture_fallback(
                    &mut model,
                    self.entity_particle_box(state),
                    |texture| {
                        if !texture.starts_with("entity/") {
                            return true;
                        }
                        let texture = texture.strip_prefix("minecraft:").unwrap_or(texture);
                        self.layers
                            .lock()
                            .expect("model layers lock poisoned")
                            .read(&format!("assets/minecraft/textures/{texture}.png"))
                            .is_some()
                    },
                )
            })
            .flatten();
        let was_missing = missing.is_some();
        if let Some(texture) = missing {
            if self
                .warned_entity_textures
                .lock()
                .expect("entity texture warning set lock poisoned")
                .insert(texture.clone())
            {
                self.report.warn(Warning::ModelFallback { id: texture });
            }
        }
        if was_missing {
            Arc::new(model)
        } else {
            baked
        }
    }

    fn has_block_model(&self, state: &str) -> bool {
        if let Some(&found) = self.block_models.read().unwrap().get(state) {
            return found;
        }
        let found = self.find_block_model(state);
        *self
            .block_models
            .write()
            .unwrap()
            .entry(state.to_owned())
            .or_insert(found)
    }

    fn find_block_model(&self, state: &str) -> bool {
        let mut layers = self.layers.lock().expect("model layers lock poisoned");
        let id = crate::blockstate::base_id(state);
        let name = id.strip_prefix("minecraft:").unwrap_or(id);
        let Some(blockstate) = layers
            .read(&format!("assets/minecraft/blockstates/{name}.json"))
            .and_then(|bytes| serde_json::from_slice::<super::json::BlockState>(&bytes).ok())
        else {
            return false;
        };
        let refs = super::resolve::select(&blockstate, &model_properties(state), 0);
        !refs.is_empty()
            && refs.iter().all(|reference| {
                super::resolve::resolve(&mut layers, &reference.model)
                    .is_ok_and(|model| model.builtin.is_none() && !model.elements.is_empty())
            })
    }

    fn entity_particle_box(&self, state: &str) -> BakedModel {
        let id = crate::blockstate::base_id(state);
        let name = id.strip_prefix("minecraft:").unwrap_or(id);
        let mut layers = self.layers.lock().expect("model layers lock poisoned");
        let particle = layers
            .read(&format!("assets/minecraft/blockstates/{name}.json"))
            .and_then(|bytes| serde_json::from_slice::<super::json::BlockState>(&bytes).ok())
            .and_then(|blockstate| {
                super::resolve::select(&blockstate, &model_properties(state), 0)
                    .into_iter()
                    .next()
            })
            .and_then(|reference| super::resolve::resolve(&mut layers, &reference.model).ok())
            .and_then(|model| super::resolve::texture_path(&model.textures, "#particle"));
        let mut result = fallback(state);
        if let Some(texture) = particle {
            for quad in &mut result.quads {
                quad.texture = Arc::from(texture.as_str());
            }
        }
        result
    }

    fn get_entity_model(
        &self,
        state: &str,
        data: &crate::entity_model::EntityData,
    ) -> Arc<BakedModel> {
        use std::hash::{Hash, Hasher};
        if matches!(
            crate::entity_model::entity_kind(state),
            Some(
                crate::entity_model::EntityKind::Skull
                    | crate::entity_model::EntityKind::DecoratedPot
            )
        ) {
            let mut hasher = rustc_hash::FxHasher::default();
            data.hash(&mut hasher);
            let key = (state.to_owned(), hasher.finish());
            let slot = {
                let mut cache = self.entities.write().expect("entity cache lock poisoned");
                Arc::clone(
                    cache
                        .entry(key)
                        .or_insert_with(|| Arc::new(std::sync::OnceLock::new())),
                )
            };
            return Arc::clone(slot.get_or_init(|| {
                let model = if crate::entity_model::entity_kind(state)
                    == Some(crate::entity_model::EntityKind::Skull)
                {
                    crate::entity_model::skull::bake(
                        state,
                        data,
                        &crate::entity_model::skull::data_dir(),
                        &self.dynamic,
                    )
                } else {
                    let mut layers = self.layers.lock().expect("model layers lock poisoned");
                    crate::entity_model::pot::bake(state, data, |texture| {
                        layers
                            .read(&format!("assets/minecraft/textures/{texture}.png"))
                            .is_some()
                    })
                };
                Arc::new(model)
            }));
        }
        if crate::entity_model::entity_kind(state) == Some(crate::entity_model::EntityKind::Banner)
        {
            let mut hasher = rustc_hash::FxHasher::default();
            data.hash(&mut hasher);
            let key = (state.to_owned(), hasher.finish());
            let slot = {
                let mut cache = self.entities.write().expect("entity cache lock poisoned");
                Arc::clone(
                    cache
                        .entry(key)
                        .or_insert_with(|| Arc::new(std::sync::OnceLock::new())),
                )
            };
            return Arc::clone(slot.get_or_init(|| {
                let model = {
                    let mut layers = self.layers.lock().expect("model layers lock poisoned");
                    crate::entity_model::banner::bake(
                        state,
                        data,
                        &mut layers,
                        &self.dynamic,
                        |id| self.warn_once(&id),
                    )
                };
                Arc::new(model.unwrap_or_else(|| {
                    self.warn_once(state);
                    self.entity_particle_box(state)
                }))
            }));
        }
        if matches!(
            crate::entity_model::entity_kind(state),
            Some(
                crate::entity_model::EntityKind::Sign
                    | crate::entity_model::EntityKind::HangingSign
            )
        ) {
            let mut hasher = rustc_hash::FxHasher::default();
            data.hash(&mut hasher);
            let key = (state.to_owned(), hasher.finish());
            let slot = {
                let mut cache = self.entities.write().expect("entity cache lock poisoned");
                Arc::clone(
                    cache
                        .entry(key)
                        .or_insert_with(|| Arc::new(std::sync::OnceLock::new())),
                )
            };
            return Arc::clone(slot.get_or_init(|| {
                let font = self.sign_font.get_or_init(|| {
                    crate::entity_model::sign::Font::load(
                        &mut self.layers.lock().expect("model layers lock poisoned"),
                    )
                });
                let block_model = self.has_block_model(state);
                let mut sign =
                    crate::entity_model::sign::bake(state, data, font, &self.dynamic, block_model);
                if block_model {
                    sign.quads
                        .retain(|quad| quad.texture.starts_with("cantera:dyn/"));
                    let mut model = self.get(state, 0).as_ref().clone();
                    model.quads.extend(sign.quads);
                    Arc::new(model)
                } else {
                    Arc::new(sign)
                }
            }));
        }
        if let Some(kind) = crate::entity_model::entity_kind(state) {
            let bake: Option<fn(&str) -> BakedModel> = match kind {
                crate::entity_model::EntityKind::Chest => Some(crate::entity_model::chest::bake),
                crate::entity_model::EntityKind::Bed => Some(crate::entity_model::bed::bake),
                crate::entity_model::EntityKind::Shulker => {
                    Some(crate::entity_model::shulker::bake)
                }
                crate::entity_model::EntityKind::Bell => Some(crate::entity_model::bell::bake),
                crate::entity_model::EntityKind::Conduit => {
                    Some(crate::entity_model::conduit::bake)
                }
                crate::entity_model::EntityKind::Lectern
                | crate::entity_model::EntityKind::EnchantingTable => {
                    Some(crate::entity_model::book::bake)
                }
                _ => None,
            };
            if let Some(bake) = bake {
                let mut hasher = rustc_hash::FxHasher::default();
                data.hash(&mut hasher);
                let key = (state.to_owned(), hasher.finish());
                let slot = {
                    let mut cache = self.entities.write().expect("entity cache lock poisoned");
                    Arc::clone(
                        cache
                            .entry(key)
                            .or_insert_with(|| Arc::new(std::sync::OnceLock::new())),
                    )
                };
                return Arc::clone(slot.get_or_init(|| Arc::new(bake(state))));
            }
        }
        if *data == crate::entity_model::EntityData::default() {
            return self.get(state, 0);
        }
        let mut hasher = rustc_hash::FxHasher::default();
        data.hash(&mut hasher);
        let key = (state.to_owned(), hasher.finish());
        let existing = self
            .entities
            .read()
            .expect("entity cache lock poisoned")
            .get(&key)
            .cloned();
        let slot = existing.unwrap_or_else(|| {
            let mut cache = self.entities.write().expect("entity cache lock poisoned");
            Arc::clone(
                cache
                    .entry(key)
                    .or_insert_with(|| Arc::new(std::sync::OnceLock::new())),
            )
        });
        Arc::clone(slot.get_or_init(|| Arc::new(self.bake(state, 0))))
    }

    /// Renders the 20x40 front face of a banner as tight RGBA bytes for UI previews.
    pub fn banner_preview_rgba(
        &self,
        base_color: &str,
        patterns: &[(&str, &str)],
    ) -> Option<Vec<u8>> {
        let mut layers = self.layers.lock().expect("model layers lock poisoned");
        crate::entity_model::banner::preview_rgba(base_color, patterns, &mut layers)
    }

    pub fn is_entity_rendered(&self, state: &str) -> bool {
        let mut layers = self.layers.lock().expect("model layers lock poisoned");
        let id = crate::blockstate::base_id(state);
        let name = id.strip_prefix("minecraft:").unwrap_or(id);
        let Some(bytes) = layers.read(&format!("assets/minecraft/blockstates/{name}.json")) else {
            return false;
        };
        let Ok(blockstate) = serde_json::from_slice::<super::json::BlockState>(&bytes) else {
            return false;
        };
        let refs = super::resolve::select(&blockstate, &crate::blockstate::properties(state), 0);
        refs.iter().any(|r| {
            super::resolve::resolve(&mut layers, &r.model).is_ok_and(|m| {
                m.builtin.as_deref() == Some("builtin/entity")
                    || (m.elements.is_empty()
                        && super::resolve::texture_path(&m.textures, "#particle").is_some())
            })
        })
    }

    fn bake(&self, state: &str, seed: u64) -> BakedModel {
        self.bake_count
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let fallback = || fallback(state);
        let id = crate::blockstate::base_id(state);
        let name = id.strip_prefix("minecraft:").unwrap_or(id);
        let path = format!("assets/minecraft/blockstates/{name}.json");
        let resolved = {
            let mut layers = self.layers.lock().expect("model layers lock poisoned");
            let Some(bytes) = layers.read(&path) else {
                drop(layers);
                self.warn_once(state);
                return fallback();
            };
            let Ok(blockstate) = serde_json::from_slice::<super::json::BlockState>(&bytes) else {
                drop(layers);
                self.warn_once(state);
                return fallback();
            };
            let refs = super::resolve::select(&blockstate, &model_properties(state), seed);
            if refs.is_empty() {
                drop(layers);
                // Some cartesian combinations of declared block properties
                // have no multipart part (for example an unattached wall).
                // They are empty states, not corrupt models.
                return BakedModel {
                    quads: Vec::new(),
                    boxes: Vec::new(),
                    occludes: [false; 6],
                    full_cube: false,
                    translucent_hint: false,
                };
            }
            let mut parts = Vec::with_capacity(refs.len());
            for reference in refs {
                match super::resolve::resolve(&mut layers, &reference.model) {
                    Ok(model) => parts.push((reference, model)),
                    Err(_) => {
                        drop(layers);
                        self.warn_once(state);
                        return fallback();
                    }
                }
            }
            parts
        };
        if let Some((_, model)) = resolved.iter().find(|(_, model)| {
            model.builtin.as_deref() == Some("builtin/entity")
                || (model.elements.is_empty()
                    && super::resolve::texture_path(&model.textures, "#particle").is_some())
        }) {
            self.warn_once(state);
            let mut result = self::fallback("minecraft:stone");
            if let Some(texture) = super::resolve::texture_path(&model.textures, "#particle") {
                for quad in &mut result.quads {
                    quad.texture = Arc::from(texture.as_str());
                }
            }
            return result;
        }
        let mut result = super::bake::bake(&resolved);
        // Bake each part separately to retain its inherited render type.
        let mut offset = 0;
        for part in &resolved {
            let count: usize = part
                .1
                .elements
                .iter()
                .map(|element| {
                    ["east", "west", "up", "down", "south", "north"]
                        .iter()
                        .filter(|face| element.faces.contains_key(**face))
                        .count()
                })
                .sum();
            let explicit = part.1.render_type.as_deref().and_then(|s| {
                match s.strip_prefix("minecraft:").unwrap_or(s) {
                    "solid" => Some(RenderLayer::Solid),
                    "cutout" | "cutout_mipped" => Some(RenderLayer::Cutout),
                    "translucent" => Some(RenderLayer::Translucent),
                    _ => None,
                }
            });
            for quad in &mut result.quads[offset..offset + count] {
                quad.layer = explicit.unwrap_or_else(|| self.texture_layer(&quad.texture));
            }
            offset += count;
        }
        result
    }

    fn texture_layer(&self, texture: &str) -> RenderLayer {
        if let Some(layer) = self.alpha_layers.read().unwrap().get(texture) {
            return *layer;
        }
        let layer = self
            .texture_image(texture)
            .map_or(RenderLayer::Solid, |image| {
                let mut layer = RenderLayer::Solid;
                for pixel in image.pixels() {
                    match pixel[3] {
                        1..=254 => return RenderLayer::Translucent,
                        0 => layer = RenderLayer::Cutout,
                        _ => (),
                    }
                }
                layer
            });
        *self
            .alpha_layers
            .write()
            .unwrap()
            .entry(texture.to_owned())
            .or_insert(layer)
    }

    fn warn_once(&self, state: &str) {
        if self
            .warned
            .lock()
            .expect("warning set lock poisoned")
            .insert(state.to_string())
        {
            self.report.warn(Warning::ModelFallback {
                id: state.to_string(),
            });
        }
    }

    pub fn warm(&self, states: &[String]) {
        states.par_iter().for_each(|s| {
            self.get(s, 0);
        });
    }

    pub fn textures(&self) -> Vec<Arc<str>> {
        let cache = self.baked.read().expect("baked cache lock poisoned");
        let entities = self.entities.read().expect("entity cache lock poisoned");
        let mut textures: Vec<_> = cache
            .values()
            .chain(entities.values())
            .filter_map(|slot| slot.get())
            .flat_map(|m| m.quads.iter().map(|q| q.texture.clone()))
            .collect();
        textures.sort_unstable();
        textures.dedup();
        textures
    }

    #[cfg(test)]
    fn bake_count(&self) -> usize {
        self.bake_count.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// Convert the hand-authored fallback shape into baked quads.
pub fn fallback(state: &str) -> BakedModel {
    let shape = crate::shape::shape_of(state);
    let full_cube = matches!(&shape, crate::shape::Shape::Cube);
    if matches!(&shape, crate::shape::Shape::Cross) {
        let quad = |pos, normal| BakedQuad {
            pos,
            uv: [[0., 0.], [0., 1.], [1., 1.], [1., 0.]],
            texture: Arc::from("cantera:flat"),
            tint: None,
            cull: None,
            normal,
            shade: true,
            layer: RenderLayer::Cutout,
        };
        return BakedModel {
            quads: vec![
                quad(
                    [[0., 0., 0.], [1., 0., 1.], [1., 1., 1.], [0., 1., 0.]],
                    [-0.707, 0., 0.707],
                ),
                quad(
                    [[1., 0., 1.], [0., 0., 0.], [0., 1., 0.], [1., 1., 1.]],
                    [0.707, 0., -0.707],
                ),
                quad(
                    [[1., 0., 0.], [0., 0., 1.], [0., 1., 1.], [1., 1., 0.]],
                    [0.707, 0., 0.707],
                ),
                quad(
                    [[0., 0., 1.], [1., 0., 0.], [1., 1., 0.], [0., 1., 1.]],
                    [-0.707, 0., -0.707],
                ),
            ],
            boxes: Vec::new(),
            occludes: [false; 6],
            full_cube: false,
            translucent_hint: true,
        };
    }
    let boxes = match shape {
        crate::shape::Shape::Cube => vec![([0, 0, 0], [16, 16, 16])],
        crate::shape::Shape::Boxes(boxes) => boxes,
        crate::shape::Shape::Cross => unreachable!(),
    };
    let cuboids = boxes
        .iter()
        .map(|(a, b)| {
            let a = a.map(|v| f32::from(v) / 16.0);
            let b = b.map(|v| f32::from(v) / 16.0);
            [
                a,
                [b[0] - a[0], 0.0, 0.0],
                [0.0, b[1] - a[1], 0.0],
                [0.0, 0.0, b[2] - a[2]],
            ]
        })
        .collect();
    let mut quads = Vec::new();
    let mut occludes = [false; 6];
    for (min, max) in boxes {
        let p = |x: u8, y: u8, z: u8| [x as f32 / 16., y as f32 / 16., z as f32 / 16.];
        let faces = [
            (
                Face::East,
                max[0] == 16,
                [
                    [max[0], min[1], min[2]],
                    [max[0], max[1], min[2]],
                    [max[0], max[1], max[2]],
                    [max[0], min[1], max[2]],
                ],
                [1., 0., 0.],
            ),
            (
                Face::West,
                min[0] == 0,
                [
                    [min[0], min[1], max[2]],
                    [min[0], max[1], max[2]],
                    [min[0], max[1], min[2]],
                    [min[0], min[1], min[2]],
                ],
                [-1., 0., 0.],
            ),
            (
                Face::Up,
                max[1] == 16,
                [
                    [min[0], max[1], min[2]],
                    [min[0], max[1], max[2]],
                    [max[0], max[1], max[2]],
                    [max[0], max[1], min[2]],
                ],
                [0., 1., 0.],
            ),
            (
                Face::Down,
                min[1] == 0,
                [
                    [min[0], min[1], max[2]],
                    [min[0], min[1], min[2]],
                    [max[0], min[1], min[2]],
                    [max[0], min[1], max[2]],
                ],
                [0., -1., 0.],
            ),
            (
                Face::South,
                max[2] == 16,
                [
                    [max[0], min[1], max[2]],
                    [max[0], max[1], max[2]],
                    [min[0], max[1], max[2]],
                    [min[0], min[1], max[2]],
                ],
                [0., 0., 1.],
            ),
            (
                Face::North,
                min[2] == 0,
                [
                    [min[0], min[1], min[2]],
                    [min[0], max[1], min[2]],
                    [max[0], max[1], min[2]],
                    [max[0], min[1], min[2]],
                ],
                [0., 0., -1.],
            ),
        ];
        for (face, boundary, points, normal) in faces {
            let full = boundary
                && match face {
                    Face::East | Face::West => {
                        min[1] == 0 && max[1] == 16 && min[2] == 0 && max[2] == 16
                    }
                    Face::Up | Face::Down => {
                        min[0] == 0 && max[0] == 16 && min[2] == 0 && max[2] == 16
                    }
                    Face::North | Face::South => {
                        min[0] == 0 && max[0] == 16 && min[1] == 0 && max[1] == 16
                    }
                };
            occludes[face.index()] |= full;
            quads.push(BakedQuad {
                pos: points.map(|[x, y, z]| p(x, y, z)),
                uv: [[0., 0.], [0., 1.], [1., 1.], [1., 0.]],
                texture: Arc::from("cantera:flat"),
                tint: None,
                cull: None,
                normal,
                shade: true,
                layer: RenderLayer::Solid,
            });
        }
    }
    BakedModel {
        quads,
        boxes: cuboids,
        occludes,
        full_cube,
        translucent_hint: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::test_jar::Zip;
    use crate::{CollectReport, NoReport};

    fn cache(
        blockstate: &str,
        model: Option<&str>,
        report: Arc<dyn Report + Send + Sync>,
    ) -> (tempfile::TempDir, BakedCache) {
        let dir = tempfile::tempdir().unwrap();
        let mut zip = Zip::new();
        zip.blockstate("test_block", blockstate);
        if let Some(model) = model {
            zip.file("assets/minecraft/models/block/test.json", model.as_bytes());
        }
        let path = zip.finish(dir.path(), "client.jar");
        let cache = BakedCache::new(&[path], &[], report).unwrap();
        (dir, cache)
    }
    const CUBE: &str = r##"{"textures":{"all":"block/stone"},"elements":[{"from":[0,0,0],"to":[16,16,16],"faces":{"east":{"texture":"#all","cullface":"east"},"west":{"texture":"#all","cullface":"west"},"up":{"texture":"#all","cullface":"up"},"down":{"texture":"#all","cullface":"down"},"south":{"texture":"#all","cullface":"south"},"north":{"texture":"#all","cullface":"north"}}}]}"##;

    fn assert_sign_text(cache: &BakedCache) {
        let state = "minecraft:oak_sign[rotation=0]";
        let empty = cache.get_entity(state, &Default::default());
        let data = crate::entity_model::EntityData {
            text_front: ["Hola".into(), String::new(), String::new(), String::new()],
            ..Default::default()
        };
        let model = cache.get_entity(state, &data);
        assert!(!empty
            .quads
            .iter()
            .any(|q| q.texture.starts_with("cantera:dyn/")));
        assert_eq!(model.quads.len(), empty.quads.len() + 1);
        assert!(empty.quads.iter().any(|q| q.texture.starts_with("block/")));
        let text = model
            .quads
            .iter()
            .find(|q| q.texture.starts_with("cantera:dyn/"))
            .unwrap();
        assert!(text.pos.iter().all(|p| p[2] < 7.33333 / 16.));
        assert!(text.pos.iter().all(|p| p[0] >= -0.001 && p[0] <= 1.001));
    }

    #[test]
    fn block_sign_keeps_text_and_caches_model_detection() {
        let dir = tempfile::tempdir().unwrap();
        let mut zip = Zip::new();
        zip.blockstate("oak_sign", r#"{"variants":{"":{"model":"block/test"}}}"#);
        zip.file("assets/minecraft/models/block/test.json", br##"{"textures":{"all":"block/oak_sign"},"elements":[{"from":[0,9.33333,7.33333],"to":[16,17.33333,8.66667],"faces":{"north":{"texture":"#all"},"south":{"texture":"#all"}}}]}"##);
        let path = zip.finish(dir.path(), "client.jar");
        let cache = BakedCache::new(&[path], &[], Arc::new(NoReport)).unwrap();
        assert_sign_text(&cache);
        let state = "minecraft:oak_sign[rotation=0]";
        assert!(cache.has_block_model(state));
        cache.layers.lock().unwrap().0.clear();
        assert!(cache.has_block_model(state));
        assert!(!cache.find_block_model(state));
    }

    #[test]
    fn entity_prefers_real_block_model_and_falls_back_without_one() {
        let dir = tempfile::tempdir().unwrap();
        let mut zip = Zip::new();
        for block in ["oak_sign", "birch_sign"] {
            zip.blockstate(block, r#"{"variants":{"":{"model":"block/test"}}}"#);
        }
        zip.file("assets/minecraft/models/block/test.json", CUBE.as_bytes());
        let path = zip.finish(dir.path(), "client.jar");
        let cache = BakedCache::new(&[path], &[], Arc::new(NoReport)).unwrap();
        for state in ["minecraft:oak_sign", "minecraft:birch_sign"] {
            let model = cache.get_entity(state, &Default::default());
            assert!(model
                .quads
                .iter()
                .all(|q| q.texture.as_ref() == "block/stone"));
        }
        let old = BakedCache::new(&[], &[], Arc::new(NoReport)).unwrap();
        let model = old.get_entity("minecraft:oak_sign", &Default::default());
        assert!(model
            .quads
            .iter()
            .any(|q| q.texture.as_ref() == "entity/signs/oak"));
    }

    #[test]
    #[ignore = "requires CANTERA_TEST_JAR"]
    fn real_client_sign_block_models() {
        let jar = std::env::var_os("CANTERA_TEST_JAR").expect("CANTERA_TEST_JAR");
        let cache = BakedCache::new(&[jar.into()], &[], Arc::new(NoReport)).unwrap();
        assert_sign_text(&cache);
        for (state, texture) in [
            ("oak_sign[rotation=0]", "block/oak_sign"),
            ("oak_wall_sign[facing=north]", "block/oak_sign"),
            (
                "oak_hanging_sign[rotation=0,attached=false]",
                "block/oak_hanging_sign",
            ),
            (
                "oak_wall_hanging_sign[facing=north]",
                "block/oak_hanging_sign",
            ),
        ] {
            let model = cache.get_entity(&format!("minecraft:{state}"), &Default::default());
            assert!(!model.quads.is_empty(), "{state}");
            assert!(
                model.quads.iter().any(|q| q.texture.as_ref() == texture),
                "{state}"
            );
        }
        let a = cache.get("minecraft:oak_sign[rotation=0]", 0);
        let b = cache.get("minecraft:oak_sign[rotation=4]", 0);
        assert_eq!(a.quads.len(), b.quads.len());
        for (a, b) in a.quads.iter().zip(&b.quads) {
            for (a, b) in a.pos.iter().zip(b.pos) {
                assert!((b[0] - (1.0 - a[2])).abs() < 0.0001);
                assert!((b[2] - a[0]).abs() < 0.0001);
            }
        }
    }

    #[test]
    #[ignore = "requires CANTERA_TEST_JAR"]
    fn real_client_partial_states_use_defaults() {
        let jar = std::env::var_os("CANTERA_TEST_JAR").expect("CANTERA_TEST_JAR");
        let cache = BakedCache::new(&[jar.into()], &[], Arc::new(NoReport)).unwrap();
        for (partial, complete) in [
            (
                "minecraft:oak_stairs[facing=north]",
                "minecraft:oak_stairs[facing=north,half=bottom,shape=straight]",
            ),
            (
                "minecraft:grass_block",
                "minecraft:grass_block[snowy=false]",
            ),
            (
                "minecraft:oak_hanging_sign[rotation=0]",
                "minecraft:oak_hanging_sign[attached=false,rotation=0]",
            ),
            ("minecraft:acacia_log", "minecraft:acacia_log[axis=y]"),
            (
                "minecraft:acacia_slab",
                "minecraft:acacia_slab[type=bottom,waterlogged=false]",
            ),
            (
                "minecraft:andesite_wall",
                "minecraft:andesite_wall[east=low,north=low,south=low,up=true,waterlogged=false,west=low]",
            ),
        ] {
            let expected = cache.get(complete, 0);
            assert!(!expected.quads.is_empty(), "{complete}");
            assert_eq!(
                cache.get(partial, 0).as_ref(),
                expected.as_ref(),
                "{partial}"
            );
        }
    }

    #[test]
    fn model_properties_fills_omitted_defaults() {
        let log = model_properties("minecraft:acacia_log");
        assert_eq!(log.get("axis").map(String::as_str), Some("y"));

        let slab = model_properties("minecraft:acacia_slab");
        assert_eq!(slab.get("type").map(String::as_str), Some("bottom"));

        let wall = model_properties("minecraft:andesite_wall");
        assert_eq!(wall.get("up").map(String::as_str), Some("true"));

        let explicit = model_properties("minecraft:acacia_log[axis=x]");
        assert_eq!(explicit.get("axis").map(String::as_str), Some("x"));
    }

    #[test]
    fn get_entity_caches_by_data() {
        let (_dir, c) = cache(
            r#"{"variants":{"":{"model":"block/test"}}}"#,
            Some(CUBE),
            Arc::new(NoReport),
        );
        let data = crate::entity_model::EntityData {
            custom_name: Some("one".into()),
            ..Default::default()
        };
        let other = crate::entity_model::EntityData {
            custom_name: Some("two".into()),
            ..Default::default()
        };
        let a = c.get_entity("minecraft:test_block", &data);
        assert!(Arc::ptr_eq(
            &a,
            &c.get_entity("minecraft:test_block", &data)
        ));
        assert!(!Arc::ptr_eq(
            &a,
            &c.get_entity("minecraft:test_block", &other)
        ));
        assert!(Arc::ptr_eq(
            &c.get_entity("minecraft:test_block", &Default::default()),
            &c.get("minecraft:test_block", 0)
        ));
        assert_eq!(c.bake_count(), 3);
    }
    #[test]
    fn builtin_without_rust_model_uses_particle_box() {
        let report = Arc::new(CollectReport::default());
        let (_dir, c) = cache(
            r#"{"variants":{"":{"model":"block/test"}}}"#,
            Some(r#"{"parent":"builtin/entity","textures":{"particle":"block/example"}}"#),
            report.clone(),
        );
        assert!(c.is_entity_rendered("minecraft:test_block"));
        let a = c.get_entity("minecraft:test_block", &Default::default());
        assert_eq!(a.quads.len(), 6);
        assert!(a
            .quads
            .iter()
            .all(|q| q.texture.as_ref() == "block/example"));
        c.get("minecraft:test_block", 1);
        assert_eq!(report.warnings().len(), 1);
    }
    #[test]
    fn cache_returns_same_arc() {
        let (_dir, c) = cache(
            r#"{"variants":{"":{"model":"block/test"}}}"#,
            Some(CUBE),
            Arc::new(NoReport),
        );
        assert!(Arc::ptr_eq(
            &c.get("minecraft:test_block", 0),
            &c.get("minecraft:test_block", 0)
        ));
    }
    #[test]
    fn seed_independent_block_is_baked_once() {
        let (_dir, c) = cache(
            r#"{"variants":{"":{"model":"block/test"}}}"#,
            Some(CUBE),
            Arc::new(NoReport),
        );
        let first = c.get("minecraft:test_block", 0);
        for seed in 1..100 {
            assert_eq!(*first, *c.get("minecraft:test_block", seed));
        }
        assert_eq!(c.bake_count(), 1);
    }

    #[test]
    fn weighted_variants_repeat_without_rebaking() {
        let (_dir, c) = cache(
            r#"{"variants":{"": [{"model":"block/test","weight":1},{"model":"block/missing","weight":1}]}}"#,
            Some(CUBE),
            Arc::new(NoReport),
        );
        let a = c.get("minecraft:test_block", 0);
        let b = c.get("minecraft:test_block", 1);
        assert_ne!(*a, *b);
        for seed in 2..100 {
            assert_eq!(
                c.get("minecraft:test_block", seed).as_ref(),
                if seed % 2 == 0 {
                    a.as_ref()
                } else {
                    b.as_ref()
                }
            );
        }
        assert_eq!(c.bake_count(), 2);
    }

    #[test]
    fn broken_model_falls_back_and_warns_once() {
        let report = Arc::new(CollectReport::default());
        let (_dir, c) = cache(
            r#"{"variants":{"":{"model":"block/missing"}}}"#,
            None,
            report.clone(),
        );
        for _ in 0..3 {
            assert_eq!(
                *c.get("minecraft:test_block", 0),
                fallback("minecraft:test_block")
            );
        }
        assert_eq!(report.warnings().len(), 1);
    }

    fn entity_asset_cache(
        block: &str,
        particle: &str,
        report: Arc<CollectReport>,
    ) -> (tempfile::TempDir, BakedCache) {
        let dir = tempfile::tempdir().unwrap();
        let mut zip = crate::assets::test_jar::Zip::new();
        zip.blockstate(
            block,
            &format!(r#"{{"variants":{{"":{{"model":"block/{block}"}}}}}}"#),
        );
        zip.file(
            &format!("assets/minecraft/models/block/{block}.json"),
            format!(r#"{{"textures":{{"particle":"block/{particle}"}}}}"#).as_bytes(),
        );
        zip.file(
            "assets/minecraft/textures/block/particle.png",
            &crate::assets::test_jar::png(1, 1, &[[1, 2, 3, 255]]),
        );
        let path = zip.finish(dir.path(), "entities.jar");
        (dir, BakedCache::new(&[path], &[], report).unwrap())
    }

    #[test]
    fn missing_entity_texture_draws_particle_box() {
        let report = Arc::new(CollectReport::default());
        let (_sign_dir, sign_cache) = entity_asset_cache("oak_sign", "particle", report.clone());
        let sign = sign_cache.get_entity("minecraft:oak_sign", &Default::default());
        assert_eq!(sign.quads.len(), 6);
        assert!(sign
            .quads
            .iter()
            .all(|quad| quad.texture.as_ref() == "block/particle"));

        let (_chest_dir, chest_cache) = entity_asset_cache("chest", "particle", report);
        let chest = chest_cache.get_entity("minecraft:chest", &Default::default());
        assert_eq!(chest.quads.len(), 6);
        assert!(chest
            .quads
            .iter()
            .all(|quad| quad.texture.as_ref() == "block/particle"));
    }

    #[test]
    fn missing_texture_warns_once() {
        let report = Arc::new(CollectReport::default());
        let (_dir, cache) = entity_asset_cache("chest", "particle", report.clone());
        cache.get_entity("minecraft:chest", &Default::default());
        cache.get_entity(
            "minecraft:chest",
            &crate::entity_model::EntityData {
                custom_name: Some("different cache entry".into()),
                ..Default::default()
            },
        );
        assert_eq!(report.warnings().len(), 1);
    }
    #[test]
    fn warm_is_parallel_safe() {
        let (_dir, c) = cache(
            r#"{"variants":{"":{"model":"block/test"}}}"#,
            Some(CUBE),
            Arc::new(NoReport),
        );
        let states: Vec<_> = (0..500)
            .map(|i| format!("minecraft:test_block_{i}"))
            .collect();
        rayon::ThreadPoolBuilder::new()
            .num_threads(4)
            .build()
            .unwrap()
            .install(|| c.warm(&states));
        assert_eq!(c.bake_count(), 500);
        c.get("minecraft:test_block_1", 0);
        assert_eq!(c.bake_count(), 500);
    }
    #[test]
    fn concurrent_duplicate_warm_bakes_only_once() {
        let (_dir, c) = cache(
            r#"{"variants":{"":{"model":"block/test"}}}"#,
            Some(CUBE),
            Arc::new(NoReport),
        );
        let states = vec!["minecraft:test_block".to_string(); 500];
        rayon::ThreadPoolBuilder::new()
            .num_threads(4)
            .build()
            .unwrap()
            .install(|| c.warm(&states));
        assert_eq!(c.bake_count(), 1);
    }
    #[test]
    fn fallback_matches_shape() {
        let model = fallback("minecraft:oak_slab[type=bottom]");
        assert!(!model.full_cube);
        assert!(model.occludes[Face::Down.index()]);
        assert!(!model.occludes[Face::Up.index()]);
        assert!(model
            .quads
            .iter()
            .all(|q| q.texture.as_ref() == "cantera:flat"));
    }
    #[test]
    fn texture_image_reads_dynamic_textures_without_assets() {
        let cache = BakedCache::new(&[], &[], Arc::new(NoReport)).unwrap();
        let image = image::RgbaImage::from_pixel(3, 2, image::Rgba([1, 2, 3, 4]));
        let key = cache.dynamic().insert(123, image.clone());
        assert_eq!(cache.texture_image(&key).as_deref(), Some(&image));
        assert!(cache.texture_image("minecraft:block/missing").is_none());
    }

    #[test]
    fn textures_are_unique_and_sorted() {
        let (_dir, c) = cache(
            r#"{"variants":{"":{"model":"block/test"}}}"#,
            Some(CUBE),
            Arc::new(NoReport),
        );
        c.get("minecraft:test_block", 0);
        assert_eq!(
            c.textures().iter().map(AsRef::as_ref).collect::<Vec<_>>(),
            vec!["block/stone"]
        );
    }
}

#[cfg(test)]
mod layer_task_tests {
    use super::*;
    use crate::assets::test_jar::Zip;
    use crate::NoReport;
    fn layer(alpha: u8, render_type: Option<&str>) -> RenderLayer {
        let dir = tempfile::tempdir().unwrap();
        let mut zip = Zip::new();
        zip.blockstate("test_block", r#"{"variants":{"":{"model":"block/test"}}}"#);
        let rt = render_type
            .map(|v| format!(r#", "render_type":"{v}""#))
            .unwrap_or_default();
        let model = format!(
            r##"{{"textures":{{"all":"block/test"}},"elements":[{{"from":[0,0,0],"to":[16,16,16],"faces":{{"up":{{"texture":"#all"}}}}}}]{rt}}}"##
        );
        zip.file("assets/minecraft/models/block/test.json", model.as_bytes());
        zip.file(
            "assets/minecraft/textures/block/test.png",
            &crate::assets::test_jar::png(1, 1, &[[1, 2, 3, alpha]]),
        );
        let path = zip.finish(dir.path(), "test.jar");
        BakedCache::new(&[path], &[], Arc::new(NoReport))
            .unwrap()
            .get("minecraft:test_block", 0)
            .quads[0]
            .layer
    }
    #[test]
    fn render_type_parsed_with_and_without_prefix() {
        for value in ["translucent", "minecraft:translucent"] {
            assert_eq!(layer(255, Some(value)), RenderLayer::Translucent);
        }
    }
    #[test]
    fn alpha_measured_when_no_render_type() {
        assert_eq!(layer(127, None), RenderLayer::Translucent);
    }
    #[test]
    fn ice_and_stained_glass_translucent() {
        assert_eq!(layer(128, None), RenderLayer::Translucent);
    }
    #[test]
    fn leaves_cutout() {
        assert_eq!(layer(0, None), RenderLayer::Cutout);
    }
    #[test]
    fn stone_solid() {
        assert_eq!(layer(255, None), RenderLayer::Solid);
    }
}
