//! "My wave" seed policy. All seed parsing/formatting stays in Rust so the
//! UI only treats seeds as opaque tokens from the station catalog.

use crate::model::StationItemDto;

/// Seed used when no specific wave station is selected.
pub const DEFAULT_WAVE_SEED: &str = "user:onyourwave";

/// Seeds that belong to the built-in mood/activity/language picker. Any other
/// active seed is shown as an "extra station" chip.
const MAIN_SEEDS: &[&str] = &[
    "activity:wake-up",
    "activity:road-trip",
    "activity:work-background",
    "activity:workout",
    "activity:fall-asleep",
    "personal:collection",
    "personal:never-heard",
    "personal:hits",
    "mood:energetic",
    "mood:happy",
    "mood:calm",
    "mood:sad",
    "local-language:russian",
    "local-language:english",
    "local-language:instrumental",
];

/// Builds the wave seed for a track. The title is an optional display hint
/// carried by the station (the wave request itself only needs the id).
pub fn track_seed(track_id: &str, title: Option<&str>) -> String {
    match title {
        Some(title) => format!("track:{track_id}:{title}"),
        None => format!("track:{track_id}"),
    }
}

/// Station category: the part of a seed before the first ':'.
/// Seeds without ':' form a category of their own.
fn seed_category(seed: &str) -> &str {
    match seed.find(':') {
        Some(idx) => &seed[..idx],
        None => seed,
    }
}

/// Applies the toggle policy to a seed list:
/// - if `seed` is active, remove it;
/// - otherwise drop the default seed plus every seed of the same category,
///   then add `seed`;
/// - if nothing is left, fall back to the default seed.
pub fn toggle_seeds(mut seeds: Vec<String>, seed: &str) -> Vec<String> {
    if seeds.iter().any(|s| s == seed) {
        seeds.retain(|s| s != seed);
    } else {
        let prefix = format!("{}:", seed_category(seed));
        seeds.retain(|s| s != DEFAULT_WAVE_SEED && !s.starts_with(&prefix));
        seeds.push(seed.to_string());
    }
    if seeds.is_empty() {
        seeds.push(DEFAULT_WAVE_SEED.to_string());
    }
    seeds
}

/// Seeds for "start my wave": keep current seeds, defaulting when empty.
pub fn my_wave_seeds(seeds: Vec<String>) -> Vec<String> {
    if seeds.is_empty() {
        vec![DEFAULT_WAVE_SEED.to_string()]
    } else {
        seeds
    }
}

/// Seeds for resetting the wave to the default one.
pub fn default_wave_seeds() -> Vec<String> {
    vec![DEFAULT_WAVE_SEED.to_string()]
}

/// True when the reset action should be offered (the wave is not default).
pub fn can_reset(seeds: &[String]) -> bool {
    !seeds.is_empty() && !seeds.iter().any(|s| s == DEFAULT_WAVE_SEED)
}

/// True when `seed` is one of the built-in main picker seeds.
pub fn is_main_seed(seed: &str) -> bool {
    MAIN_SEEDS.contains(&seed)
}

/// Human-readable fallback label for a seed. Track/playlist seeds encode
/// their label; everything else is shown verbatim (the UI can still replace
/// it with the catalog label when the seed is in the fetched station list).
pub fn seed_label(seed: &str) -> String {
    if let Some(rest) = seed.strip_prefix("track:")
        && let Some((_, title)) = rest.split_once(':')
        && !title.is_empty()
    {
        return title.to_string();
    }
    if seed.starts_with("playlist:") {
        return "Волна по плейлисту".to_string();
    }
    seed.to_string()
}

/// Active non-catalog station chip, when the first seed is neither the default
/// wave nor one of the built-in main seeds.
pub fn active_extra_station(seeds: &[String]) -> Option<StationItemDto> {
    let first = seeds.first()?;
    if seeds.iter().any(|s| s == DEFAULT_WAVE_SEED) || is_main_seed(first) {
        return None;
    }
    Some(StationItemDto {
        label: seed_label(first),
        seed: first.clone(),
    })
}
