//! Invalid UTF-8 XML declarations and content, shared by parser and portable CLI tests.
pub const REJECTED: &[&str] = &[
    "<?xml?><ComicInfo/>",
    "<?xml unknown?><ComicInfo/>",
    "<?xml version=1.0?><ComicInfo/>",
    "<?xml version='1.0'encoding='UTF-8'?><ComicInfo/>",
    "<?xml version='1.0' encoding='UTF-8' encoding='UTF-8'?><ComicInfo/>",
    "<?xml version='1.0' standalone='no' encoding='utf-8'?><ComicInfo/>",
    "<?xml version='1.0' encoding='US-ASCII'?><ComicInfo><Title>星</Title></ComicInfo>",
    "<?xml version='1.0' standalone='true'?><ComicInfo/>",
    "<?xml version='1.0' hidden='yes'?><ComicInfo/>",
    "<?xml version='1.&#48;'?><ComicInfo/>",
    "<?xml version='2.0'?><ComicInfo/>",
    "<ComicInfo><Title>]]></Title></ComicInfo>",
    "\x0c",
    "<?xml version='1.0' encoding='UTF-16'?><ComicInfo/>",
    "<?xml standalone='yes'?><ComicInfo/>",
];

pub const CORRECTED: &str = concat!(
    "\u{feff}<?xml \r\nversion = '1.0' encoding=\"Utf-8\" standalone='no' ?>",
    "<?xml-stylesheet type='text/xsl'?><ComicInfo note='a]]>b'>",
    "<Title>第１話 &amp; ★</Title><Manga>YesAndRightToLeft</Manga></ComicInfo>"
);
