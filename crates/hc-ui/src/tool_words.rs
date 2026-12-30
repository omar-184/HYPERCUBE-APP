//! What All Tools says about each tool besides its name: its own icon, a
//! line on what it does, and other words people look for it by.

use crate::Language;

/// More about one tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct About {
    /// The tool's id in [`crate::tools::TOOLS`].
    pub id: &'static str,
    /// Its icon: lines on a grid of 24.
    pub icon: &'static str,
    /// What it does, in English.
    pub en: &'static str,
    /// The same in Arabic.
    pub ar: &'static str,
    /// Other words for it in both languages, phrases apart by `|`.
    pub words: &'static str,
}

impl About {
    /// What the tool does, in a language.
    pub fn text(&self, lang: Language) -> &'static str {
        match lang {
            Language::English => self.en,
            Language::Arabic => self.ar,
        }
    }
}

/// More about the tool with this id.
pub fn about(id: &str) -> Option<&'static About> {
    ABOUT.iter().find(|a| a.id == id)
}

/// Letters as they are compared in a search: small, Arabic ones without
/// their marks and with the forms people mix up (أ/ا, ة/ه, ى/ي) as one.
pub fn folded(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|c| !matches!(*c as u32, 0x064B..=0x065F | 0x0670 | 0x0640))
        .map(|c| match c {
            'أ' | 'إ' | 'آ' | 'ٱ' => 'ا',
            'ة' => 'ه',
            'ى' | 'ئ' => 'ي',
            'ؤ' => 'و',
            c => c,
        })
        .collect()
}

const fn a(
    id: &'static str,
    icon: &'static str,
    en: &'static str,
    ar: &'static str,
    words: &'static str,
) -> About {
    About {
        id,
        icon,
        en,
        ar,
        words,
    }
}

/// Every tool's, in the order of [`crate::tools::TOOLS`].
pub const ABOUT: &[About] = &[
    a(
        "read",
        "M12 6c-2-1.5-5-2-9-2v14c4 0 7 .5 9 2 2-1.5 5-2 9-2V4c-4 0-7 .5-9 2z M12 6v14",
        "Opens a file to read it.",
        "يفتح ملفًا لقراءته.",
        "open|view|show|فتح|عرض",
    ),
    a(
        "organize",
        "M4 4h6v7H4z M14 4h6v7h-6z M4 15h6v5H4z M14 15h6v5h-6z",
        "Puts pages in a new order, and turns or removes them.",
        "يرتب الصفحات من جديد ويدوّرها أو يحذفها.",
        "arrange|reorder pages|move pages|إعادة ترتيب|نقل الصفحات",
    ),
    a(
        "merge",
        "M4 4h6v6H4z M14 4h6v6h-6z M7 10v4h10v-4 M12 14v6 M9 17l3 3 3-3",
        "Joins several PDF files into one.",
        "يجمع عدة ملفات PDF في ملف واحد.",
        "join|combine|add files together|append|ضم|جمع|وصل",
    ),
    a(
        "split",
        "M12 4v5 M12 9H6v4 M12 9h6v4 M3 14h6v6H3z M15 14h6v6h-6z",
        "Makes several files out of one.",
        "يقسم الملف إلى عدة ملفات.",
        "separate|divide|cut|تجزئة|فصل",
    ),
    a(
        "rotate",
        "M20 12a8 8 0 1 1-3-6.2 M20 3v5h-5",
        "Turns pages that lie on their side or upside down.",
        "يدوّر الصفحات المقلوبة أو الجانبية.",
        "turn|sideways|upside down|قلب|لف",
    ),
    a(
        "remove-pages",
        "M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z M14 3v5h5 M9 14h6",
        "Makes a copy without the pages you name.",
        "ينشئ نسخة من دون الصفحات التي تحددها.",
        "delete pages|erase pages|drop|مسح صفحات|إزالة صفحات",
    ),
    a(
        "extract-pages",
        "M13 3H6a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h7 M12 12h9 M18 9l3 3-3 3",
        "Makes a new file of only the pages you name.",
        "ينشئ ملفًا جديدًا من الصفحات التي تحددها فقط.",
        "take out pages|save pages|keep pages|copy pages|أخذ صفحات|نسخ صفحات",
    ),
    a(
        "sort",
        "M7 4v16 M4 17l3 3 3-3 M17 20V4 M14 7l3-3 3 3",
        "Reverses the pages, or mixes front and back scans.",
        "يعكس ترتيب الصفحات أو يدمج مسح الوجه والظهر.",
        "reverse|odd even|interleave|double sided|عكس|فردي زوجي",
    ),
    a(
        "crop",
        "M6 2v16h16 M2 6h16v16",
        "Cuts the margins. What is cut stays in the file, unseen; use Blacken to delete it.",
        "يقتص الهوامش. ما يُقتص يبقى في الملف مخفيًا؛ استخدم التسويد لحذفه.",
        "trim|cut margins|قص|هوامش",
    ),
    a(
        "n-up",
        "M4 3h16v18H4z M12 3v18 M4 12h16",
        "Puts several pages on each sheet, to save paper.",
        "يضع عدة صفحات على كل ورقة لتوفير الورق.",
        "2 pages on one|two pages|booklet|handout|صفحتان في ورقة",
    ),
    a(
        "page-size",
        "M5 3h14v18H5z M9 8L8 7m0 0v3m0-3h3 M15 16l1 1m0 0v-3m0 3h-3 M8 7l8 10",
        "Fits every page to one paper size.",
        "يجعل كل الصفحات بمقاس ورق واحد.",
        "a4|letter|resize|scale|paper|مقاس|تكبير|تصغير",
    ),
    a(
        "page-numbers",
        "M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z M14 3v5h5 M10.5 13l1.5-1v5 M10.5 17h3",
        "Writes a number on every page.",
        "يكتب رقمًا على كل صفحة.",
        "numbering|pagination|footer|ترقيم",
    ),
    a(
        "watermark",
        "M12 3s6 6.5 6 11a6 6 0 0 1-12 0c0-4.5 6-11 6-11z",
        "Writes a word or puts a picture across every page.",
        "يكتب كلمة أو يضع صورة على كل صفحة.",
        "stamp|logo|confidential|draft|ختم|شعار|سري|مسودة",
    ),
    a(
        "overlay",
        "M4 4h11v11H4z M9 9h11v11H9z",
        "Lays a page over or under every page, like a letterhead.",
        "يضع صفحة فوق كل صفحة أو تحتها، مثل ورق المراسلات.",
        "letterhead|background|stamp|ورق رسمي|خلفية",
    ),
    a(
        "header",
        "M5 3h14v18H5z M5 7.5h14 M5 16.500h14 M8 5.300h8 M8 18.800h8",
        "Writes a header and a footer on the pages: page number, date, file name or your own words. You can change or remove them later.",
        "يكتب رأسًا وتذييلًا على الصفحات: رقم الصفحة أو التاريخ أو اسم الملف أو كلماتك. يمكنك تغييرهما أو إزالتهما لاحقًا.",
        "footer|header|date|file name|page number|ترويسة|تاريخ|اسم الملف|رقم الصفحة",
    ),
    a(
        "bates",
        "M5 3h14v18H5z M8 12.500v4.500 M7 13.500l1-1 M10.500 12.500h2v4.500h-2z M15 12.500h2l-1 4.500 M8 7h8",
        "Gives every page a number that counts on over many files, as law firms do.",
        "يعطي كل صفحة رقمًا يستمر عبر عدة ملفات، كما في الملفات القانونية.",
        "numbering|legal|case|exhibit|stamp|قانوني|قضية|ترقيم",
    ),
    a(
        "background",
        "M5 3h14v18H5z M5 12l9-9 M5 18L19 4 M8 21l11-11 M14 21l5-5",
        "Puts a color or a picture under the pages. You can change or remove it later.",
        "يضع لونًا أو صورة تحت الصفحات. يمكنك تغييرها أو إزالتها لاحقًا.",
        "color|paper|picture behind|لون|ورق|صورة خلف",
    ),
    a(
        "certificate",
        "M4 4h16v11H4z M7 8h7 M7 11h4 M17 13a2.5 2.5 0 1 0 0 5 2.5 2.5 0 1 0 0-5 M15.500 17.500V22l1.500-1 1.500 1v-4.500",
        "Signs with a certificate file, so that others can see who signed and whether the file was changed since. Makes a certificate if you have none.",
        "يوقّع بملف شهادة رقمية، فيرى الآخرون من وقّع وهل تغيّر الملف بعدها. وينشئ لك شهادة إن لم تكن لديك.",
        "digital signature|pfx|p12|certify|seal|توقيع رقمي|شهادة|ختم",
    ),
    a(
        "signatures",
        "M12 3l8 3v6c0 5-3.500 8-8 9-4.500-1-8-4-8-9V6z M8.500 12l2.500 2.500 4.500-5",
        "Shows who signed a PDF with a certificate, and whether it was changed since.",
        "يعرض من وقّع ملف PDF بشهادة رقمية، وهل تغيّر الملف بعد التوقيع.",
        "verify|validate|digital signature|certificate|تحقق|صلاحية|توقيع رقمي",
    ),
    a(
        "links",
        "M10 14a4 4 0 0 0 6 0l3-3a4 4 0 0 0-6-6l-1 1 M14 10a4 4 0 0 0-6 0l-3 3a4 4 0 0 0 6 6l1-1",
        "Adds links to a web page or to another page, and changes or removes those that are there.",
        "يضيف روابط إلى صفحة ويب أو إلى صفحة أخرى، ويغير الموجودة أو يزيلها.",
        "url|web address|hyperlink|mail|عنوان|موقع|رابط",
    ),
    a(
        "edit-scan",
        "M3 8V4h4 M17 4h4v4 M7 20H3v-4 M7 9h8 M7 13h4 M12 20l1-3.500 6-6 2.500 2.500-6 6z",
        "Turns the page of a scan into text that you can change. Shows the numbers beside the original to be checked first.",
        "يحوّل صفحة ممسوحة ضوئيًا إلى نص يمكنك تغييره. ويعرض الأرقام بجانب الأصل لمراجعتها أولًا.",
        "scanned|change scan|picture to text|edit picture|convert scan|ممسوح|تعديل الصورة|صفحة مصورة",
    ),
    a(
        "ocr",
        "M3 8V4h4 M17 4h4v4 M21 16v4h-4 M7 20H3v-4 M7 9h10 M7 12h10 M7 15h6",
        "Reads the text in scans and photos, on this device.",
        "يقرأ النص في المسح الضوئي والصور على هذا الجهاز.",
        "recognize text|searchable|scan to text|picture to text|image to text|scanned|تعرف ضوئي|ممسوح|صورة إلى نص",
    ),
    a(
        "ocr-area",
        "M4 9V4h5 M15 4h5v5 M20 15v5h-5 M9 20H4v-5 M9 12h6 M12 9v6",
        "Reads the text in a box you draw on the page.",
        "يقرأ النص داخل مربع ترسمه على الصفحة.",
        "snip|copy text|select text|نسخ|تحديد",
    ),
    a(
        "extract-images",
        "M4 5h16v14H4z M4 16l5-5 4 4 2-2 5 5 M15.5 9.5h.01",
        "Saves the pictures that are in the file.",
        "يحفظ الصور الموجودة في الملف.",
        "images|photos|save pictures|حفظ الصور",
    ),
    a(
        "compare",
        "M4 4h7v16H4z M13 4h7v16h-7z M6 9h3 M15 9h3 M15 13h3",
        "Shows what changed between two files.",
        "يظهر ما تغير بين ملفين.",
        "difference|changes|versions|فرق|اختلاف",
    ),
    a(
        "protect",
        "M6 11h12v9H6z M8.5 11V8a3.5 3.5 0 0 1 7 0v3",
        "Locks the file with a password.",
        "يقفل الملف بكلمة مرور.",
        "password|lock|encrypt|secure|كلمة مرور|كلمة سر|قفل|تشفير",
    ),
    a(
        "unlock",
        "M6 11h12v9H6z M8.5 11V8a3.5 3.5 0 0 1 6.8-1.2",
        "Makes a copy without the password. You need to know it.",
        "ينشئ نسخة من دون كلمة المرور. يجب أن تعرفها.",
        "remove password|decrypt|password|إزالة كلمة المرور|كلمة سر",
    ),
    a(
        "redact",
        "M4 6h16 M4 10h16 M4 14h9 M4 18h6 M13 16h8v4h-8z",
        "Deletes what is under the boxes you draw, for good.",
        "يحذف نهائيًا ما تحت المربعات التي ترسمها.",
        "hide|black out|censor|anonymize|delete text|patient name|إخفاء|طمس|حذف نص",
    ),
    a(
        "sign",
        "M3 17c3 0 5-11 8-11s-3 11 0 11 2.500-5 4.500-5 0 5 2 5h3.500 M3 21h18",
        "Puts your signature on the page.",
        "يضع توقيعك على الصفحة.",
        "signature|initials|إمضاء",
    ),
    a(
        "annotate",
        "M4 5h16v11h-9l-4 4v-4H4z M8 9h8 M8 12h5",
        "Highlights text, draws, and adds notes.",
        "يظلل النص ويرسم ويضيف ملاحظات.",
        "highlight|comment|note|draw|underline|markup|تظليل|ملاحظة|رسم",
    ),
    a(
        "edit",
        "M4 20h4L19 9l-4-4L4 16z M13 7l4 4",
        "Changes, adds and removes text on the page, and adds pictures.",
        "يغير نص الصفحة ويضيف إليه ويحذف منه، ويضيف صورًا.",
        "change text|write|add text|delete text|تعديل|كتابة|إضافة نص",
    ),
    a(
        "flatten",
        "M12 4l9 4.500-9 4.500-9-4.500z M3 14l9 4.500 9-4.500",
        "Makes form answers and notes part of the page, so nobody can change them.",
        "يجعل إجابات النماذج والملاحظات جزءًا من الصفحة فلا يغيرها أحد.",
        "lock form|fix|burn in|print form|تثبيت|دمج الملاحظات",
    ),
    a(
        "form",
        "M4 4h16v16H4z M8 9h8 M8 14h2 M13 14h3",
        "Adds boxes that others can fill in.",
        "يضيف خانات يملؤها الآخرون.",
        "form fields|make form|check box|حقول|خانات",
    ),
    a(
        "fill-form",
        "M4 4h16v16H4z M8 12l3 3 5-6",
        "Fills in the boxes of a form.",
        "يملأ خانات النموذج.",
        "answer|complete form|ملء|استمارة",
    ),
    a(
        "metadata",
        "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18z M12 11v5 M12 8h.01",
        "Changes the title, author and keywords kept in the file.",
        "يغير العنوان والمؤلف والكلمات المفتاحية المحفوظة في الملف.",
        "properties|title|author|keywords|خصائص|عنوان|مؤلف",
    ),
    a(
        "remove-metadata",
        "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18z M8 12h8",
        "Removes the author, dates and program names hidden in the file. The pages stay the same.",
        "يزيل المؤلف والتواريخ وأسماء البرامج المخفية في الملف. تبقى الصفحات كما هي.",
        "privacy|clean|anonymous|author|خصوصية|تنظيف",
    ),
    a(
        "bookmarks",
        "M7 3h10v18l-5-4-5 4z",
        "Changes the list of contents beside the pages.",
        "يغير قائمة المحتويات بجانب الصفحات.",
        "outline|table of contents|chapters|فهرس|محتويات",
    ),
    a(
        "viewer-prefs",
        "M3 5h18v13H3z M9 21h6 M12 18v3",
        "Chooses how the file looks when others open it.",
        "يحدد كيف يظهر الملف عند فتحه لدى الآخرين.",
        "open full screen|start page|initial view|ملء الشاشة|صفحة البداية",
    ),
    a(
        "repair",
        "M14 6a4 4 0 0 1 5 5l-9 9-4-4 9-9z M5 5l4 4",
        "Rescues what can be read from a damaged file.",
        "ينقذ ما يمكن قراءته من ملف تالف.",
        "fix|broken|damaged|corrupt|recover|تالف|معطوب|استعادة",
    ),
    a(
        "compress",
        "M12 3v6 M9 6l3 3 3-3 M12 21v-6 M9 18l3-3 3 3 M4 12h16",
        "Makes the file smaller, to send it by mail.",
        "يصغّر حجم الملف لإرساله بالبريد.",
        "smaller|reduce size|shrink|zip|email|تصغير|تقليل الحجم",
    ),
    a(
        "web-optimize",
        "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18z M3 12h18 M12 3c3 3 3 15 0 18 M12 3c-3 3-3 15 0 18",
        "Lets the first page show in a browser before the whole file has loaded.",
        "يتيح ظهور الصفحة الأولى في المتصفح قبل تحميل الملف كله.",
        "linearize|fast web view|website|موقع|متصفح",
    ),
    a(
        "to-pdf",
        "M4 12h9 M10 9l3 3-3 3 M13 3h5a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2h-5",
        "Makes a PDF from Word, Excel, PowerPoint, Markdown, text or pictures.",
        "ينشئ PDF من Word أو Excel أو PowerPoint أو Markdown أو نص أو صور.",
        "word to pdf|excel to pdf|powerpoint to pdf|ppt to pdf|doc to pdf|docx to pdf|xlsx to pdf|text to pdf|markdown to pdf|create pdf|make pdf|وورد إلى PDF|اكسل إلى PDF|بوربوينت إلى PDF",
    ),
    a(
        "from-pdf",
        "M20 12h-9 M17 9l3 3-3 3 M11 3H6a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h5",
        "Makes a Word, Excel, Markdown or text file from a PDF.",
        "ينشئ ملف Word أو Excel أو Markdown أو نصًا من PDF.",
        "pdf to word|pdf to excel|pdf to text|pdf to docx|pdf to xlsx|pdf to markdown|export|PDF إلى وورد|PDF إلى اكسل",
    ),
    a(
        "images-to-pdf",
        "M3 5h11v9H3z M3 12l3-3 3 3 2-2 3 3 M17 9h4v11H9v-3",
        "Makes a PDF with a picture on each page.",
        "ينشئ PDF في كل صفحة منه صورة.",
        "jpg to pdf|jpeg to pdf|png to pdf|picture to pdf|photo to pdf|image to pdf|scan|صورة إلى PDF|مسح",
    ),
    a(
        "pdf-to-images",
        "M3 4h12v10H3z M3 12l3-3 3 3 2-2 4 4 M19 9v10 M16 16l3 3 3-3",
        "Saves each page as a picture.",
        "يحفظ كل صفحة كصورة.",
        "pdf to jpg|pdf to png|pdf to jpeg|pdf to picture|screenshot|PDF إلى صورة",
    ),
    a(
        "office",
        "M4 4h16v16H4z M4 9h16 M10 9v11",
        "Opens Word, Excel and PowerPoint files to change them.",
        "يفتح ملفات Word و Excel و PowerPoint لتعديلها.",
        "word|excel|powerpoint|docx|xlsx|pptx|spreadsheet|slides|وورد|اكسل|بوربوينت|جدول|عرض",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::TOOLS;

    #[test]
    fn every_tool_has_its_own_icon_and_a_line() {
        let ids: Vec<_> = TOOLS.iter().map(|t| t.id).collect();
        for id in &ids {
            let a = about(id).unwrap_or_else(|| panic!("{id}"));
            assert!(a.en.ends_with('.') && a.ar.ends_with('.'), "{id}");
            assert!(a.icon.starts_with('M') && !a.words.is_empty(), "{id}");
        }
        assert_eq!(ABOUT.len(), TOOLS.len());
        let mut icons: Vec<_> = ABOUT.iter().map(|a| a.icon).collect();
        icons.sort_unstable();
        icons.dedup();
        assert_eq!(icons.len(), ABOUT.len());
    }

    #[test]
    fn letters_people_mix_up_are_one() {
        assert_eq!(folded("إضافة علامة"), folded("اضافه علامه"));
        assert_eq!(folded("نَصّ"), "نص");
        assert_eq!(folded("PDF"), "pdf");
    }
}
