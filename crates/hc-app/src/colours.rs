//! What the colours of the menus are called.

use hc_ui::Language;

const NAMES: &[(&str, &str, &str)] = &[
    ("auto", "Automatic", "تلقائي"),
    ("none", "None", "بلا لون"),
    ("000000", "Black", "أسود"),
    ("FFFFFF", "White", "أبيض"),
    ("44546A", "Slate", "رمادي مزرق"),
    ("7F7F7F", "Gray", "رمادي"),
    ("D9D9D9", "Light gray", "رمادي فاتح"),
    ("C00000", "Dark red", "أحمر داكن"),
    ("FF0000", "Red", "أحمر"),
    ("ED7D31", "Orange", "برتقالي"),
    ("FFC000", "Gold", "ذهبي"),
    ("FFFF00", "Yellow", "أصفر"),
    ("FFDC00", "Bright yellow", "أصفر ساطع"),
    ("FF8AC4", "Pink", "وردي"),
    ("92D050", "Light green", "أخضر فاتح"),
    ("00B050", "Green", "أخضر"),
    ("70AD47", "Olive green", "أخضر زيتوني"),
    ("00B0F0", "Light blue", "أزرق فاتح"),
    ("0070C0", "Blue", "أزرق"),
    ("002060", "Dark blue", "أزرق داكن"),
    ("7030A0", "Purple", "بنفسجي"),
    ("F8CBAD", "Peach", "خوخي"),
    ("FFE699", "Pale yellow", "أصفر باهت"),
    ("C6E0B4", "Pale green", "أخضر باهت"),
    ("BDD7EE", "Pale blue", "أزرق باهت"),
    ("D9E1F2", "Ice blue", "أزرق ثلجي"),
    // Word's names for its highlights
    ("yellow", "Yellow", "أصفر"),
    ("green", "Bright green", "أخضر ساطع"),
    ("cyan", "Turquoise", "فيروزي"),
    ("magenta", "Pink", "وردي"),
    ("red", "Red", "أحمر"),
    ("blue", "Blue", "أزرق"),
    ("darkYellow", "Dark yellow", "أصفر داكن"),
    ("lightGray", "Light gray", "رمادي فاتح"),
    ("darkGray", "Dark gray", "رمادي داكن"),
];

/// The name of a colour of a menu, by its code there.
pub fn name(code: &str, lang: Language) -> String {
    NAMES
        .iter()
        .find(|n| n.0 == code)
        .map_or(code, |(_, english, arabic)| match lang {
            Language::English => english,
            Language::Arabic => arabic,
        })
        .into()
}
