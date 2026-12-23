//! What the menus of the Excel editor offer. An item's name is an action:
//! one of `hc_office::book::ACTIONS`, or `run:TOOL` and `ask:TOOL` for a
//! tool used at once and one whose form opens beside the sheet.

use hc_office::book::{FilterValue, Looks};
use hc_ui::Language;

use crate::ui::WordItem;
use crate::word::{size_label, swatch};
use crate::{all_tools, language, with_state};

/// An action's name, and what it is called in English and Arabic.
type Named = &'static [(&'static str, &'static str, &'static str)];

pub const COLORS: [&str; 20] = [
    "000000", "44546A", "7F7F7F", "FFFFFF", "C00000", "FF0000", "FFC000", "FFFF00", "92D050",
    "00B050", "00B0F0", "0070C0", "002060", "7030A0", "F8CBAD", "FFE699", "C6E0B4", "BDD7EE",
    "D9E1F2", "D9D9D9",
];

const SIZES: [f32; 14] = [
    8.0, 9.0, 10.0, 11.0, 12.0, 14.0, 16.0, 18.0, 20.0, 24.0, 28.0, 36.0, 48.0, 72.0,
];

const INSERT: Named = &[
    ("chart:column", "Column chart", "مخطط أعمدة"),
    ("chart:bar", "Bar chart", "مخطط أشرطة"),
    ("chart:line", "Line chart", "مخطط خطي"),
    ("chart:pie", "Pie chart", "مخطط دائري"),
    ("chart:scatter", "Scatter chart", "مخطط مبعثر"),
    ("ask:insert.chart", "Other chart", "مخطط آخر"),
    ("table", "Table", "جدول"),
    ("ask:insert.pivotTable", "Pivot table", "جدول محوري"),
    ("picture-file", "Picture", "صورة"),
    ("ask:insert.shape", "Shape", "شكل"),
    ("ask:insert.textBox", "Text box", "مربع نص"),
    ("run:insert.checkbox", "Boxes to tick", "خانات اختيار"),
    ("ask:data.validation", "List to pick from", "قائمة للاختيار"),
    ("ask:insert.link", "Link", "رابط"),
    ("ask:review.newComment", "Comment", "تعليق"),
    ("ask:insert.equation", "Equation", "معادلة"),
    ("ask:insert.symbol", "Symbol", "رمز"),
];

const SUM: Named = &[
    ("sum:SUM", "Sum", "المجموع"),
    ("sum:AVERAGE", "Average", "المتوسط"),
    ("sum:COUNT", "Count numbers", "عدد الأرقام"),
    ("sum:MAX", "Largest", "الأكبر"),
    ("sum:MIN", "Smallest", "الأصغر"),
    ("ask:formulas.insertFunction", "Other function", "دالة أخرى"),
];

const BORDERS: Named = &[
    ("borders:all", "All borders", "كل الحدود"),
    ("borders:outside", "Outside", "الحدود الخارجية"),
    ("borders:thickOutside", "Thick outside", "حدود خارجية سميكة"),
    ("borders:bottom", "Bottom", "أسفل"),
    ("borders:top", "Top", "أعلى"),
    ("borders:left", "Left", "يسار"),
    ("borders:right", "Right", "يمين"),
    ("borders:doubleBottom", "Double bottom", "سفلي مزدوج"),
    (
        "borders:topDoubleBottom",
        "Top and double bottom",
        "علوي وسفلي مزدوج",
    ),
    ("borders:none", "No borders", "بلا حدود"),
    ("ask:home.drawBorder", "Other lines", "خطوط أخرى"),
];

const PLACE: Named = &[
    ("top", "At the top", "في الأعلى"),
    ("middle", "In the middle", "في الوسط"),
    ("bottom", "At the bottom", "في الأسفل"),
    ("run:home.increaseIndent", "Further in", "زيادة المسافة"),
    ("run:home.decreaseIndent", "Less far in", "إنقاص المسافة"),
    ("ask:home.orientation", "Turn the text", "تدوير النص"),
    ("run:home.shrinkToFit", "Shrink to fit", "تصغير ليلائم"),
];

const CELLS: Named = &[
    ("row-add", "Insert rows", "إدراج صفوف"),
    ("col-add", "Insert columns", "إدراج أعمدة"),
    ("ask:home.insertCells", "Insert cells", "إدراج خلايا"),
    ("row-del", "Delete rows", "حذف الصفوف"),
    ("col-del", "Delete columns", "حذف الأعمدة"),
    ("ask:home.deleteCells", "Delete cells", "حذف خلايا"),
    ("run:home.hideRows", "Hide rows", "إخفاء الصفوف"),
    ("run:home.hideColumns", "Hide columns", "إخفاء الأعمدة"),
    ("run:home.unhideRows", "Show hidden rows", "إظهار الصفوف"),
    (
        "run:home.unhideColumns",
        "Show hidden columns",
        "إظهار الأعمدة",
    ),
    ("ask:home.rowHeight", "Row height", "ارتفاع الصف"),
    ("ask:home.columnWidth", "Column width", "عرض العمود"),
    (
        "run:home.autofitColumnWidth",
        "Fit the columns to the text",
        "ملاءمة الأعمدة للنص",
    ),
    (
        "ask:data.group",
        "Group rows or columns",
        "تجميع صفوف أو أعمدة",
    ),
];

const DATA: Named = &[
    ("sort-up", "Sort A to Z", "ترتيب تصاعدي"),
    ("sort-down", "Sort Z to A", "ترتيب تنازلي"),
    (
        "ask:data.sort",
        "Sort by several columns",
        "ترتيب حسب عدة أعمدة",
    ),
    ("filter", "Filter buttons", "أزرار التصفية"),
    ("clear-filter", "Show all rows", "إظهار كل الصفوف"),
    (
        "ask:data.removeDuplicates",
        "Remove repeated rows",
        "إزالة الصفوف المكررة",
    ),
    (
        "ask:data.textToColumns",
        "Split text into columns",
        "تقسيم النص إلى أعمدة",
    ),
    (
        "ask:home.conditionalFormat",
        "Looks by value",
        "تنسيق حسب القيمة",
    ),
    ("ask:data.subtotal", "Subtotals", "مجاميع فرعية"),
];

const HERE: Named = &[
    ("cut", "Cut", "قص"),
    ("copy", "Copy", "نسخ"),
    ("paste", "Paste", "لصق"),
    ("ask:edit.pasteSpecial", "Paste only a part", "لصق جزء فقط"),
    ("clear", "Clear", "مسح"),
    ("clear-looks", "Clear the looks", "مسح التنسيق"),
    ("row-add", "Insert rows", "إدراج صفوف"),
    ("col-add", "Insert columns", "إدراج أعمدة"),
    ("row-del", "Delete rows", "حذف الصفوف"),
    ("col-del", "Delete columns", "حذف الأعمدة"),
    ("sort-up", "Sort A to Z", "ترتيب تصاعدي"),
    ("sort-down", "Sort Z to A", "ترتيب تنازلي"),
    ("ask:review.newComment", "Comment", "تعليق"),
    ("ask:insert.link", "Link", "رابط"),
    (
        "ask:home.formatCells",
        "All looks of the cells",
        "كل تنسيقات الخلايا",
    ),
];

const COLUMNS: Named = &[
    ("cut", "Cut", "قص"),
    ("copy", "Copy", "نسخ"),
    ("paste", "Paste", "لصق"),
    ("col-add", "Insert columns", "إدراج أعمدة"),
    ("col-del", "Delete columns", "حذف الأعمدة"),
    ("clear", "Clear", "مسح"),
    ("ask:home.columnWidth", "Column width", "عرض العمود"),
    (
        "run:home.autofitColumnWidth",
        "Fit the columns to the text",
        "ملاءمة الأعمدة للنص",
    ),
    ("run:home.hideColumns", "Hide columns", "إخفاء الأعمدة"),
    (
        "run:home.unhideColumns",
        "Show hidden columns",
        "إظهار الأعمدة",
    ),
];

const ROWS: Named = &[
    ("cut", "Cut", "قص"),
    ("copy", "Copy", "نسخ"),
    ("paste", "Paste", "لصق"),
    ("row-add", "Insert rows", "إدراج صفوف"),
    ("row-del", "Delete rows", "حذف الصفوف"),
    ("clear", "Clear", "مسح"),
    ("ask:home.rowHeight", "Row height", "ارتفاع الصف"),
    ("run:home.hideRows", "Hide rows", "إخفاء الصفوف"),
    ("run:home.unhideRows", "Show hidden rows", "إظهار الصفوف"),
];

const TAB: Named = &[
    ("ask:sheet.rename", "Rename", "إعادة تسمية"),
    ("sheet-copy", "Make a copy", "إنشاء نسخة"),
    ("sheet-before", "Move towards the first", "نقل نحو الأولى"),
    ("sheet-after", "Move towards the last", "نقل نحو الأخيرة"),
    ("ask:sheet.tabColor", "Tab color", "لون علامة التبويب"),
    ("rtl", "Change the direction", "تغيير الاتجاه"),
    ("run:sheet.hide", "Hide", "إخفاء"),
    (
        "ask:sheet.unhide",
        "Show a hidden sheet",
        "إظهار ورقة مخفية",
    ),
    ("ask:review.protectSheet", "Protect", "حماية"),
    ("sheet-del", "Delete", "حذف"),
];

const OBJECT: Named = &[
    ("object-del", "Delete", "حذف"),
    (
        "ask:arrange.bringForward",
        "Bring forward",
        "إحضار إلى الأمام",
    ),
    (
        "ask:arrange.sendBackward",
        "Send backward",
        "إرسال إلى الخلف",
    ),
    ("ask:object.move", "Place and size", "الموضع والحجم"),
];

const CHART: Named = &[
    ("ask:chart.changeType", "Kind of chart", "نوع المخطط"),
    (
        "ask:chart.set",
        "Title, legend and axes",
        "العنوان ووسيلة الإيضاح والمحاور",
    ),
    (
        "ask:chart.addElement",
        "Add to the chart",
        "إضافة إلى المخطط",
    ),
    ("ask:chart.selectData", "Its data", "بيانات المخطط"),
    ("ask:chart.changeColors", "Colors", "الألوان"),
    (
        "run:chart.switchRowColumn",
        "Swap rows and columns",
        "تبديل الصفوف والأعمدة",
    ),
];

fn item(id: String, label: String, on: bool) -> WordItem {
    WordItem {
        id: id.into(),
        label: label.into(),
        on,
        color: slint::Brush::default(),
    }
}

fn named(all: Named, lang: Language) -> Vec<WordItem> {
    all.iter()
        .map(|(id, english, arabic)| {
            let label = match lang {
                Language::English => english,
                Language::Arabic => arabic,
            };
            item((*id).into(), (*label).into(), false)
        })
        .collect()
}

/// Colours, and the choice of none under them.
fn colors(what: &str, lang: Language) -> (Vec<WordItem>, Vec<WordItem>) {
    let all = COLORS
        .iter()
        .map(|hex| WordItem {
            color: swatch(u32::from_str_radix(hex, 16).unwrap_or(0)),
            ..item(
                format!("{what}:{hex}"),
                crate::colours::name(hex, lang),
                false,
            )
        })
        .collect();
    let (id, english, arabic) = match what {
        "fill" => ("fill:none", "No fill", "بلا تعبئة"),
        _ => ("color:auto", "Automatic", "تلقائي"),
    };
    let none = match lang {
        Language::English => english,
        Language::Arabic => arabic,
    };
    let other = match (what, lang) {
        ("fill", Language::English) => ("ask:home.fillColor", "Other color"),
        ("fill", Language::Arabic) => ("ask:home.fillColor", "لون آخر"),
        (_, Language::English) => ("ask:home.fontColor", "Other color"),
        (_, Language::Arabic) => ("ask:home.fontColor", "لون آخر"),
    };
    let more = vec![
        item(id.into(), none.into(), false),
        item(other.0.into(), other.1.into(), false),
    ];
    (all, more)
}

/// What a number format is called.
pub fn format_name(code: &str, lang: Language) -> String {
    let known = match code {
        "General" | "" => "General",
        "0.00" | "0" | "#,##0" | "#,##0.00" => "Number",
        "0%" | "0.00%" => "Percentage",
        "@" => "Text",
        "0.00E+00" => "Scientific",
        c if c.starts_with('_') => "Accounting",
        c if c.contains(['$', '€', '£']) => "Currency",
        c if c.contains('y') || c.contains('d') => "Short Date",
        c if c.contains('h') || c.contains('s') => "Time",
        c if c.contains('/') => "Fraction",
        c => c,
    };
    all_tools::name(known, lang)
}

fn looks() -> Looks {
    with_state(|s| s.sheet.as_ref().map(|st| st.book.looks())).unwrap_or_default()
}

/// A menu's items, and the names under its colours.
pub fn items(kind: &str) -> (Vec<WordItem>, Vec<WordItem>) {
    let lang = language();
    let list = match kind {
        "color" | "fill" => return colors(kind, lang),
        "insert" => named(INSERT, lang),
        "sum" => named(SUM, lang),
        "borders" => named(BORDERS, lang),
        "place" => named(PLACE, lang),
        "cells" => named(CELLS, lang),
        "data" => {
            let on = looks().filtered;
            let mut all = named(DATA, lang);
            for one in all.iter_mut().filter(|i| i.id == "filter") {
                one.on = on;
            }
            all
        }
        "columns" => named(COLUMNS, lang),
        "rows" => named(ROWS, lang),
        "tab" => named(TAB, lang),
        "here" => match with_state(|s| s.sheet.as_ref()?.picked.map(|p| p.1)) {
            Some("chart") => [named(CHART, lang), named(OBJECT, lang)].concat(),
            Some(kind) => {
                let own = match kind {
                    "shape" => Some(("ask:shape.setText", "Words", "النص")),
                    "equation" => {
                        Some(("ask:equation.edit", "Change the equation", "تعديل المعادلة"))
                    }
                    "control" => Some(("ask:control.format", "What it does", "ما يفعله")),
                    "slicer" => Some(("run:slicer.clear", "Show all rows", "إظهار كل الصفوف")),
                    _ => None,
                };
                let own = own.map(|(id, english, arabic)| {
                    let label = match lang {
                        Language::English => english,
                        Language::Arabic => arabic,
                    };
                    item(id.into(), label.into(), false)
                });
                own.into_iter().chain(named(OBJECT, lang)).collect()
            }
            None => named(HERE, lang),
        },
        "font" => {
            let now = looks().font;
            hc_office::deck::font_names()
                .into_iter()
                .map(|n| item(format!("font:{n}"), n.clone(), n == now))
                .collect()
        }
        "size" => {
            let now = looks().size;
            SIZES
                .iter()
                .map(|n| item(format!("size:{n}"), size_label(*n), *n == now))
                .collect()
        }
        "format" => {
            let now = format_name(&looks().format, lang);
            let mut all: Vec<WordItem> = hc_office::book::FORMATS
                .iter()
                .map(|f| {
                    let label = all_tools::name(f, lang);
                    let on = label == now;
                    item(format!("format:{f}"), label, on)
                })
                .collect();
            let other = match lang {
                Language::English => "Other format",
                Language::Arabic => "تنسيق آخر",
            };
            all.push(item("ask:home.numberFormat".into(), other.into(), false));
            all
        }
        _ => Vec::new(),
    };
    (list, Vec::new())
}

/// How many values the filter list shows; the rest keep their marks.
const LISTED: usize = 1000;

/// The values a filter lets through, each with whether it does now.
pub fn filter_items(values: &[FilterValue], lang: Language) -> Vec<WordItem> {
    let word = |english: &str, arabic: &str| match lang {
        Language::English => english.to_string(),
        Language::Arabic => arabic.to_string(),
    };
    let mut all = vec![
        item("sort-up".into(), word("Sort A to Z", "ترتيب تصاعدي"), false),
        item(
            "sort-down".into(),
            word("Sort Z to A", "ترتيب تنازلي"),
            false,
        ),
        item(
            "filter-done".into(),
            word("Show the marked rows", "إظهار الصفوف المحددة"),
            false,
        ),
        item(
            "filter-all".into(),
            word("Mark all or none", "تحديد الكل أو لا شيء"),
            values.iter().all(|v| v.on),
        ),
    ];
    all.extend(values.iter().take(LISTED).enumerate().map(|(i, v)| {
        let mark = if v.on { "✓ " } else { "" };
        let text = if v.text.is_empty() {
            word("(empty)", "(فارغ)")
        } else {
            v.text.clone()
        };
        item(format!("filter-value:{i}"), format!("{mark}{text}"), v.on)
    }));
    if values.len() > LISTED {
        let n = values.len();
        all.push(item(
            "filter-more".into(),
            word(
                &format!("The first {LISTED} of {n} values; the others stay as they are"),
                &format!("أول {LISTED} من {n} قيمة؛ تبقى القيم الأخرى كما هي"),
            ),
            false,
        ));
    }
    all
}

/// The tools that menus name, to test that there are such tools.
#[cfg(test)]
fn all_named() -> Vec<&'static str> {
    [
        INSERT, SUM, BORDERS, PLACE, CELLS, DATA, HERE, COLUMNS, ROWS, TAB, OBJECT, CHART,
    ]
    .concat()
    .iter()
    .map(|(id, ..)| *id)
    .collect()
}

/// What the app does by itself, not the engine.
#[cfg(test)]
const OWN: [&str; 7] = [
    "cut",
    "copy",
    "paste",
    "picture-file",
    "sheet-copy",
    "sheet-before",
    "sheet-after",
];

#[cfg(test)]
mod tests {
    use super::*;
    use hc_office::book::Book;

    #[test]
    fn menus_offer_only_what_there_is() {
        let tools: Vec<&str> = Book::tools().iter().map(|t| t.id).collect();
        for id in all_named() {
            let known = match id.split_once(':') {
                Some(("run" | "ask", tool)) => tools.contains(&tool),
                _ => {
                    OWN.contains(&id)
                        || id == "object-del"
                        || hc_office::book::ACTIONS
                            .iter()
                            .any(|a| a.split(':').next() == id.split(':').next())
                }
            };
            assert!(known, "{id}");
        }
        let mut b = Book::blank(false);
        for (id, ..) in BORDERS.iter().filter(|b| b.0.starts_with("borders")) {
            b.act(id).unwrap();
        }
        for hex in COLORS {
            b.act(&format!("fill:{hex}")).unwrap();
        }
        b.act("fill:none").unwrap();
        b.act("color:auto").unwrap();
        for f in hc_office::book::FORMATS {
            b.act(&format!("format:{f}")).unwrap();
        }
    }

    #[test]
    fn formats_have_names() {
        assert_eq!(format_name("General", Language::English), "General");
        assert_eq!(format_name("0.0%", Language::English), "0.0%");
        assert_eq!(format_name("yyyy-mm-dd", Language::English), "Short Date");
    }

    #[test]
    fn a_filter_lists_its_values_marked() {
        let all = filter_items(
            &[FilterValue::new("A", true), FilterValue::new("", false)],
            Language::English,
        );
        assert_eq!(all.len(), 6);
        assert!(all[4].on && !all[5].on && !all[3].on);
        let many = vec![FilterValue::new("x", true); LISTED + 5];
        let all = filter_items(&many, Language::English);
        assert_eq!(all.len(), 4 + LISTED + 1);
        assert!(all.last().unwrap().label.contains("of 1005 values"));
    }
}
