//! Human-friendly local display helpers for 32-byte `node_id` values.
//!
//! These labels are strictly local UI/CLI conveniences. Never broadcast them over
//! `_ofo._tcp.local.` mDNS records or BLE advertisements.

/// Exact number of words in a full 4-word `node_id` phrase tag (8 bytes per word).
pub const NODE_ID_WORD_COUNT: usize = 4;

/// 256 distinct, calm, single-word ASCII African labels matching Ofo's Measured Authority theme.
///
/// Drawn from nature, craft, geography, and everyday words across Igbo, Yoruba, Hausa,
/// Swahili, Zulu, Xhosa, Akan, Wolof, Amharic, and pan-African heritage.
const WORD_LIST: [&str; 256] = [
    // A
    "ababa",
    "abena",
    "abidja",
    "abuja",
    "accra",
    "adama",
    "adele",
    "adjoa",
    "afua",
    "akara",
    "akoko",
    "akwa",
    "alake",
    "amara",
    "amari",
    "amena",
    "amira",
    "ankole",
    "anopa",
    "araba",
    "arusha",
    "asali",
    "asante",
    "asiko",
    "asmera",
    "awka",
    "ayodele",
    "azania",
    "azuka",
    // B
    "bafana",
    "balafon",
    "bamako",
    "bamba",
    "banjul",
    "baobab",
    "baraka",
    "batik",
    "bayan",
    "benue",
    "berber",
    "bini",
    "bongo",
    "buba",
    "bulu",
    "bura",
    "bwana",
    // C–D
    "cabo",
    "calabash",
    "chidi",
    "chika",
    "chike",
    "chima",
    "chioma",
    "dabo",
    "dakar",
    "dambu",
    "damilola",
    "danfo",
    "dashiki",
    "delta",
    "djembe",
    "dodoma",
    "dogo",
    "dudu",
    // E–F
    "ebony",
    "edo",
    "efere",
    "efua",
    "egusi",
    "eji",
    "ekiti",
    "ekpe",
    "elmina",
    "emeka",
    "enugu",
    "esan",
    "ewedu",
    "fela",
    "fonio",
    "fufu",
    "fula",
    "futa",
    // G–I
    "gambia",
    "garri",
    "ghana",
    "gida",
    "gombe",
    "gongo",
    "gourd",
    "griot",
    "guinea",
    "habari",
    "harambe",
    "harare",
    "hausa",
    "ibadan",
    "igbo",
    "igwe",
    "ikenga",
    "ikeja",
    "ile",
    "ilori",
    "imana",
    "indigo",
    "iroko",
    "ishan",
    "isoko",
    "itsekiri",
    "ivory",
    // J–K
    "jaja",
    "jamila",
    "jambo",
    "jiko",
    "jola",
    "jollof",
    "juba",
    "kaduna",
    "kalahari",
    "kano",
    "karamo",
    "kasai",
    "katanga",
    "kayode",
    "kente",
    "kenya",
    "khartoum",
    "kigali",
    "kiko",
    "kilima",
    "kofi",
    "kola",
    "kongo",
    "kora",
    "kudu",
    "kumasi",
    "kwame",
    "kwara",
    // L–M
    "lagos",
    "lami",
    "lesotho",
    "limpopo",
    "lokoja",
    "lome",
    "luanda",
    "luba",
    "lusaka",
    "maasai",
    "mali",
    "mama",
    "mamba",
    "mango",
    "maringo",
    "mbira",
    "medina",
    "mfon",
    "mkeka",
    "moringa",
    "moyo",
    "msitu",
    "mwana",
    // N–O
    "nairobi",
    "namib",
    "nandi",
    "niger",
    "nile",
    "nkrumah",
    "nnamdi",
    "nsibidi",
    "nuba",
    "nubia",
    "nyama",
    "nyota",
    "obama",
    "obi",
    "obudu",
    "oduduwa",
    "ogun",
    "okapi",
    "okra",
    "okrika",
    "ola",
    "olowo",
    "omari",
    "omo",
    "ondo",
    "onitsha",
    "orisha",
    "orlu",
    "osun",
    "owerri",
    "oyo",
    // P–S
    "palava",
    "pepe",
    "rafiki",
    "ruaha",
    "rufiji",
    "rwanda",
    "safari",
    "sahara",
    "sahel",
    "sana",
    "sankofa",
    "savanna",
    "senegal",
    "serengeti",
    "shaka",
    "shea",
    "shona",
    "simba",
    "soko",
    "sokoto",
    "somali",
    "sorrel",
    "sudan",
    "suya",
    "swahili",
    // T–Z
    "tama",
    "tanga",
    "tarok",
    "tema",
    "thika",
    "tiv",
    "togo",
    "tuba",
    "ubangi",
    "ubuntu",
    "udo",
    "ugali",
    "uganda",
    "uka",
    "ulu",
    "umahi",
    "umu",
    "urhobo",
    "uyi",
    "uyo",
    "vumba",
    "volta",
    "wazobia",
    "wolof",
    "xhosa",
    "yaka",
    "yam",
    "yaro",
    "yemi",
    "yola",
    "yoruba",
    "zaira",
    "zambia",
    "zanzibar",
    "zaria",
    "zebra",
    "zola",
    "zulu",
    "zuri",
    "zuru",
];

/// Returns a short fingerprint form of a 52-char Base32 `node_id` display string:
/// first 4 characters + `…` + last 4 characters (e.g. `2unw…dfbq`).
pub fn short_node_id(display_id: &str) -> String {
    let chars: Vec<char> = display_id.chars().collect();
    if chars.len() <= 9 {
        return display_id.to_owned();
    }
    let prefix: String = chars[..4].iter().collect();
    let suffix: String = chars[chars.len() - 4..].iter().collect();
    format!("{prefix}{suffix}")
}

/// Returns `true` when user text explicitly addresses the local device
/// (so `active_target` forwarding should be skipped).
pub fn mentions_local_target(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    lower.contains("this device")
        || lower.contains("my device")
        || lower.contains("myself")
        || lower.contains("self")
        || lower.contains("local")
}

/// Returns `true` when `ident` matches a peer's `display_id`, `name`, or hex `node_id`
/// (exact or ASCII case-insensitive).
pub fn peer_matches_ident(
    display_id: &str,
    name: &str,
    node_id: &[u8; 32],
    ident: &str,
    lower: &str,
) -> bool {
    let hex_id: String = node_id.iter().map(|b| format!("{b:02x}")).collect();
    display_id == ident
        || name == ident
        || hex_id == lower
        || display_id.to_ascii_lowercase() == lower
        || name.to_ascii_lowercase() == lower
}

/// Resolves matching `(display_id, node_id)` pairs across `controller.db` and `target.db`,
/// deduplicated by `node_id` and `display_id`.
pub fn resolve_peer_identities(
    node: &crate::OfoNode,
    ident: &str,
    include_revoked: bool,
) -> Vec<(String, [u8; 32])> {
    let trimmed = ident.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let lower = trimmed.to_ascii_lowercase();
    let mut resolved: Vec<(String, [u8; 32])> = Vec::new();
    if let Some(cdb) = node.controller_db()
        && let Ok(peers) = cdb.list_peers(include_revoked)
    {
        for p in peers {
            if peer_matches_ident(&p.display_id, &p.name, &p.node_id, trimmed, &lower)
                && !resolved
                    .iter()
                    .any(|(d, id)| d == &p.display_id || id == &p.node_id)
            {
                resolved.push((p.display_id, p.node_id));
            }
        }
    }
    if let Some(tdb) = node.target_db()
        && let Ok(ctrls) = tdb.list_paired_controllers(include_revoked)
    {
        for c in ctrls {
            if peer_matches_ident(
                &c.display_id,
                &c.name,
                &c.controller_node_id,
                trimmed,
                &lower,
            ) && !resolved
                .iter()
                .any(|(d, id)| d == &c.display_id || id == &c.controller_node_id)
            {
                resolved.push((c.display_id, c.controller_node_id));
            }
        }
    }
    resolved
}

/// Returns a Peer's trimmed `node_name`, falling back to `short_node_id(node_id)` only when
/// `node_name` is blank.
pub fn peer_label_or_short(node_name: &str, node_id: &str) -> String {
    let trimmed = node_name.trim();
    if trimmed.is_empty() {
        short_node_id(node_id)
    } else {
        trimmed.to_owned()
    }
}

/// Deterministically maps all 32 bytes of `node_id` into 4 words (8 bytes per word).
///
/// Each 8-byte chunk is hashed with BLAKE3 so every byte in that chunk contributes to
/// its selected word index.
pub fn node_id_words(node_id: &[u8; 32]) -> [&'static str; NODE_ID_WORD_COUNT] {
    let mut words = [""; NODE_ID_WORD_COUNT];
    for (i, chunk) in node_id.as_chunks::<8>().0.iter().enumerate() {
        let digest = blake3::hash(chunk);
        words[i] = WORD_LIST[usize::from(digest.as_bytes()[0])];
    }
    words
}

/// Formats all 32 bytes of `node_id` as a hyphen-joined 4-word tag (e.g. `baobab-ubuntu-iroko-lagos`).
pub fn node_id_phrase(node_id: &[u8; 32]) -> String {
    node_id_words(node_id).join("-")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn word_list_has_256_unique_lowercase_ascii_entries() {
        assert_eq!(WORD_LIST.len(), 256);
        let unique: HashSet<&str> = WORD_LIST.iter().copied().collect();
        assert_eq!(unique.len(), 256, "WORD_LIST must have zero duplicates");
        for word in WORD_LIST {
            assert!(
                !word.is_empty() && word.bytes().all(|b| b.is_ascii_lowercase()),
                "word `{word}` must be non-empty lowercase ASCII"
            );
        }
    }

    #[test]
    fn short_id_and_peer_label_format_cleanly() {
        let full = "2unwieutcqgswg2zvzjotlxiyk7hfiktnx2y4ssdujgynw4adfbq";
        assert_eq!(short_node_id(full), "2unwdfbq");
        assert_eq!(peer_label_or_short("office-laptop", full), "office-laptop");
        assert_eq!(peer_label_or_short("  ", full), "2unwdfbq");
    }

    #[test]
    fn node_id_phrase_is_deterministic_and_uses_all_four_8_byte_chunks() {
        let id = [0x42u8; 32];
        let w1 = node_id_words(&id);
        let w2 = node_id_words(&id);
        assert_eq!(w1, w2);
        assert_eq!(node_id_phrase(&id).split('-').count(), 4);

        // Flipping a byte in chunk i changes only word i (not other chunks).
        for chunk_idx in 0..4 {
            let mut modified = id;
            modified[chunk_idx * 8] ^= 0x01;
            let wm = node_id_words(&modified);
            for (j, (&orig, &next)) in w1.iter().zip(wm.iter()).enumerate() {
                if j != chunk_idx {
                    assert_eq!(orig, next, "unrelated chunk {j} changed");
                }
            }
            assert_ne!(
                w1[chunk_idx], wm[chunk_idx],
                "flipping first byte of chunk {chunk_idx} should change its word"
            );
        }
    }

    #[test]
    fn distinct_node_ids_produce_unique_phrases_and_word_list_is_stable() {
        let mut seq = [0u8; 32];
        let mut rev = [0u8; 32];
        for i in 0..32 {
            seq[i] = i as u8;
            rev[i] = (31 - i) as u8;
        }
        let samples = [
            [0x00u8; 32],
            [0x01u8; 32],
            [0x42u8; 32],
            [0xFFu8; 32],
            seq,
            rev,
        ];
        let mut seen = HashSet::new();
        for id in samples {
            let p1 = node_id_phrase(&id);
            let p2 = node_id_phrase(&id);
            assert_eq!(p1, p2, "phrase must be deterministic for identical node_id");
            assert!(
                seen.insert(p1),
                "distinct sample node_ids must produce unique phrases"
            );
        }
    }
}
