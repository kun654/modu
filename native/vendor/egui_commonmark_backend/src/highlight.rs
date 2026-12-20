//! 轻量级代码高亮：按语言做词法切分，输出带颜色的 `LayoutJob`。
//!
//! 替代 `egui_extras::syntax_highlighting`（后者只内置了 Rust/C/C++/Python/TOML）。
//! 颜色沿用原项目 highlight.js 主题的 CSS 变量（见 `src/styles.css` 的 `--hl-*`）。

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId, TextStyle, Ui};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Comment,
    Meta,
    Keyword,
    String,
    Number,
    Function,
    Type,
    Tag,
}

struct Colors {
    text: Color32,
    comment: Color32,
    keyword: Color32,
    string: Color32,
    number: Color32,
    function: Color32,
    ty: Color32,
    tag: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

impl Colors {
    fn new(dark: bool, text: Color32) -> Self {
        if dark {
            Self {
                text,
                comment: rgb(0x8b949e),
                keyword: rgb(0xff7b72),
                string: rgb(0xa5d6ff),
                number: rgb(0x79c0ff),
                function: rgb(0xd2a8ff),
                ty: rgb(0xffa657),
                tag: rgb(0x7ee787),
            }
        } else {
            Self {
                text,
                comment: rgb(0x6e7781),
                keyword: rgb(0xcf222e),
                string: rgb(0x0a3069),
                number: rgb(0x0550ae),
                function: rgb(0x8250df),
                ty: rgb(0x953800),
                tag: rgb(0x116329),
            }
        }
    }

    fn get(&self, kind: Kind) -> Color32 {
        match kind {
            Kind::Text => self.text,
            Kind::Comment | Kind::Meta => self.comment,
            Kind::Keyword => self.keyword,
            Kind::String => self.string,
            Kind::Number => self.number,
            Kind::Function => self.function,
            Kind::Type => self.ty,
            Kind::Tag => self.tag,
        }
    }
}

type Token = (usize, usize, Kind);

fn push_token(out: &mut Vec<Token>, start: usize, end: usize, kind: Kind) {
    if end > start {
        out.push((start, end, kind));
    }
}

fn build_job(text: &str, tokens: &[Token], colors: &Colors, font: FontId) -> LayoutJob {
    let mut job = LayoutJob::default();
    let mut pos = 0;
    for &(start, end, kind) in tokens {
        if start < pos || end > text.len() || start >= end {
            continue;
        }
        if start > pos {
            job.append(
                &text[pos..start],
                0.0,
                TextFormat::simple(font.clone(), colors.text),
            );
        }
        job.append(
            &text[start..end],
            0.0,
            TextFormat::simple(font.clone(), colors.get(kind)),
        );
        pos = end;
    }
    if pos < text.len() {
        job.append(
            &text[pos..],
            0.0,
            TextFormat::simple(font, colors.text),
        );
    }
    job
}

/// 纯函数版本，方便测试。
pub(crate) fn highlight_job(
    text: &str,
    lang: &str,
    dark: bool,
    font: FontId,
    text_color: Color32,
) -> LayoutJob {
    let colors = Colors::new(dark, text_color);
    let norm = lang
        .trim()
        .trim_start_matches('{')
        .trim_start_matches('.')
        .trim_end_matches('}')
        .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();

    let mut tokens = Vec::new();
    match norm.as_str() {
        "html" | "htm" | "xml" | "svg" | "xhtml" | "vue" => scan_html(text, &mut tokens),
        "diff" | "patch" => scan_diff(text, &mut tokens),
        "markdown" | "md" => scan_markdown(text, &mut tokens),
        _ => {
            if let Some(spec) = code_spec(&norm) {
                scan_code(text, spec, &mut tokens);
            }
        }
    }
    build_job(text, &tokens, &colors, font)
}

/// 入口：在代码块渲染时替代 egui_extras 的高亮实现。
pub(crate) fn highlight(ui: &Ui, text: &str, lang: &str) -> LayoutJob {
    let venv = ui.visuals();
    highlight_job(
        text,
        lang,
        venv.dark_mode,
        TextStyle::Monospace.resolve(ui.style()),
        venv.text_color(),
    )
}

// ---------- 语言配置 ----------

struct Spec {
    keywords: &'static [&'static str],
    types: &'static [&'static str],
    def_fn: &'static [&'static str],
    def_type: &'static [&'static str],
    line_comments: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    quotes: &'static [u8],
    triple_quotes: bool,
    backtick_newline: bool,
    /// 标识符/字符串后面紧跟这些字符时按「键名」着色（JSON 的 `:`、TOML 的 `=`）
    attr_before: &'static [u8],
    case_insensitive: bool,
    /// `#` 只有出现在词首才算注释（Shell/YAML）
    hash_boundary: bool,
    /// Rust 的 `#[...]` / `#![...]`
    hash_attr: bool,
    /// Python 装饰器 / Swift 属性 `@name`
    at_meta: bool,
    /// Rust 宏 `name!`
    macro_bang: bool,
    /// CSS 颜色 `#fff`
    hash_hex: bool,
    /// Shell：`$VAR` 变量与行首命令着色
    shell: bool,
}

const EMPTY: &[&str] = &[];

static RUST: Spec = Spec {
    keywords: &["as","async","await","break","const","continue","crate","dyn","else","enum","extern","false","fn","for","if","impl","in","let","loop","match","mod","move","mut","pub","ref","return","self","Self","static","struct","super","trait","true","type","unsafe","use","where","while"],
    types: &["bool","char","str","i8","i16","i32","i64","i128","isize","u8","u16","u32","u64","u128","usize","f32","f64","String","Vec","Option","Result","Box","Rc","Arc","Cell","RefCell","HashMap","HashSet","BTreeMap","Path","PathBuf","OsStr","OsString","Cow","Some","None","Ok","Err","Send","Sync","Copy","Clone","Debug","Display","Default","Iterator"],
    def_fn: &["fn"],
    def_type: &["struct","enum","trait","type","union","impl"],
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    quotes: b"\"",
    triple_quotes: false,
    backtick_newline: false,
    attr_before: b"",
    case_insensitive: false,
    hash_boundary: false,
    hash_attr: true,
    at_meta: false,
    macro_bang: true,
    hash_hex: false,
    shell: false,
};

static JS: Spec = Spec {
    keywords: &["async","await","break","case","catch","class","const","continue","debugger","default","delete","do","else","export","extends","finally","for","from","function","if","import","in","instanceof","let","new","of","return","static","super","switch","this","throw","try","typeof","var","void","while","with","yield","true","false","null","undefined"],
    types: &["Array","Boolean","Date","Error","Function","JSON","Map","Math","Number","Object","Promise","Proxy","RegExp","Set","String","Symbol","WeakMap","WeakSet","console","window","document","globalThis","Infinity","NaN"],
    def_fn: &["function"],
    def_type: &["class","extends"],
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    quotes: b"\"'`",
    triple_quotes: false,
    backtick_newline: true,
    attr_before: b"",
    case_insensitive: false,
    hash_boundary: false,
    hash_attr: false,
    at_meta: false,
    macro_bang: false,
    hash_hex: false,
    shell: false,
};

static TS: Spec = Spec {
    keywords: &["abstract","any","as","asserts","async","await","bigint","boolean","break","case","catch","class","const","continue","debugger","declare","default","delete","do","else","enum","export","extends","false","finally","for","from","function","get","if","implements","import","in","instanceof","interface","is","keyof","let","module","namespace","never","new","null","number","object","of","override","private","protected","public","readonly","return","satisfies","set","static","string","super","switch","symbol","this","throw","true","try","type","typeof","undefined","unknown","var","void","while","with","yield"],
    types: &["Array","Boolean","Date","Error","Function","JSON","Map","Math","Number","Object","Promise","Record","RegExp","Set","String","Symbol","Partial","Required","Readonly","Pick","Omit","console","window","document"],
    def_fn: &["function"],
    def_type: &["class","interface","enum","type","namespace"],
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    quotes: b"\"'`",
    triple_quotes: false,
    backtick_newline: true,
    attr_before: b"",
    case_insensitive: false,
    hash_boundary: false,
    hash_attr: false,
    at_meta: false,
    macro_bang: false,
    hash_hex: false,
    shell: false,
};

static JSON: Spec = Spec {
    keywords: &["true", "false", "null"],
    types: EMPTY,
    def_fn: EMPTY,
    def_type: EMPTY,
    line_comments: EMPTY,
    block_comment: None,
    quotes: b"\"",
    triple_quotes: false,
    backtick_newline: false,
    attr_before: b":",
    case_insensitive: false,
    hash_boundary: false,
    hash_attr: false,
    at_meta: false,
    macro_bang: false,
    hash_hex: false,
    shell: false,
};

static BASH: Spec = Spec {
    keywords: &["if","then","else","elif","fi","for","while","until","do","done","case","esac","in","function","return","break","continue","select","time"],
    types: &["echo","cd","pwd","export","local","readonly","declare","unset","shift","source","alias","exit","read","printf","test","eval","exec","set","trap","umask","wait","kill","true","false","sudo"],
    def_fn: &["function"],
    def_type: EMPTY,
    line_comments: &["#"],
    block_comment: None,
    quotes: b"\"'",
    triple_quotes: false,
    backtick_newline: false,
    attr_before: b"",
    case_insensitive: false,
    hash_boundary: true,
    hash_attr: false,
    at_meta: false,
    macro_bang: false,
    hash_hex: false,
    shell: true,
};

static PYTHON: Spec = Spec {
    keywords: &["and","as","assert","async","await","break","class","continue","def","del","elif","else","except","finally","for","from","global","if","import","in","is","lambda","nonlocal","not","or","pass","raise","return","try","while","with","yield","True","False","None","self","cls"],
    types: &["bool","bytes","dict","float","frozenset","int","list","object","set","str","tuple","type","print","len","range","open","enumerate","zip","map","filter","sum","min","max","any","all","sorted","reversed","isinstance","issubclass","super","abs","round","repr","input","iter","next","getattr","setattr","hasattr","Exception","ValueError","TypeError","KeyError"],
    def_fn: &["def"],
    def_type: &["class"],
    line_comments: &["#"],
    block_comment: None,
    quotes: b"\"'",
    triple_quotes: true,
    backtick_newline: false,
    attr_before: b"",
    case_insensitive: false,
    hash_boundary: false,
    hash_attr: false,
    at_meta: true,
    macro_bang: false,
    hash_hex: false,
    shell: false,
};

static C: Spec = Spec {
    keywords: &["auto","break","case","const","continue","default","do","else","enum","extern","for","goto","if","inline","register","restrict","return","sizeof","static","struct","switch","typedef","union","volatile","while","NULL","true","false"],
    types: &["bool","char","double","float","int","long","short","signed","unsigned","void","size_t","ssize_t","int8_t","int16_t","int32_t","int64_t","uint8_t","uint16_t","uint32_t","uint64_t","intptr_t","uintptr_t","FILE"],
    def_fn: EMPTY,
    def_type: &["struct","enum","union","typedef"],
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    quotes: b"\"'",
    triple_quotes: false,
    backtick_newline: false,
    attr_before: b"",
    case_insensitive: false,
    hash_boundary: false,
    hash_attr: false,
    at_meta: false,
    macro_bang: false,
    hash_hex: false,
    shell: false,
};

static CPP: Spec = Spec {
    keywords: &["alignas","alignof","and","asm","auto","break","case","catch","class","concept","const","constexpr","const_cast","continue","co_await","co_return","co_yield","decltype","default","delete","do","dynamic_cast","else","enum","explicit","export","extern","false","for","friend","goto","if","inline","mutable","namespace","new","noexcept","nullptr","operator","or","private","protected","public","register","reinterpret_cast","requires","return","sizeof","static","static_assert","static_cast","struct","switch","template","this","thread_local","throw","try","typedef","typeid","typename","union","using","virtual","volatile","while","xor","true"],
    types: &["bool","char","char8_t","char16_t","char32_t","double","float","int","long","short","signed","unsigned","void","wchar_t","size_t","string","vector","map","set","unordered_map","unordered_set","shared_ptr","unique_ptr","optional","pair","tuple","array"],
    def_fn: EMPTY,
    def_type: &["class","struct","enum","namespace","union"],
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    quotes: b"\"'",
    triple_quotes: false,
    backtick_newline: false,
    attr_before: b"",
    case_insensitive: false,
    hash_boundary: false,
    hash_attr: false,
    at_meta: false,
    macro_bang: false,
    hash_hex: false,
    shell: false,
};

static GO: Spec = Spec {
    keywords: &["break","case","chan","const","continue","default","defer","else","fallthrough","for","func","go","goto","if","import","interface","map","package","range","return","select","struct","switch","type","var","true","false","nil","iota"],
    types: &["bool","byte","complex64","complex128","error","float32","float64","int","int8","int16","int32","int64","rune","string","uint","uint8","uint16","uint32","uint64","uintptr","any","make","len","cap","new","append","copy","delete","panic","recover","print","println","fmt"],
    def_fn: &["func"],
    def_type: &["type","struct","interface"],
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    quotes: b"\"'`",
    triple_quotes: false,
    backtick_newline: true,
    attr_before: b"",
    case_insensitive: false,
    hash_boundary: false,
    hash_attr: false,
    at_meta: false,
    macro_bang: false,
    hash_hex: false,
    shell: false,
};

static JAVA: Spec = Spec {
    keywords: &["abstract","assert","break","case","catch","class","const","continue","default","do","else","enum","extends","final","finally","for","goto","if","implements","import","instanceof","interface","native","new","package","private","protected","public","return","static","strictfp","super","switch","synchronized","this","throw","throws","transient","try","volatile","while","var","record","sealed","permits","yield","true","false","null"],
    types: &["boolean","byte","char","double","float","int","long","short","void","String","Object","Integer","Long","Double","Float","Boolean","Character","List","ArrayList","Map","HashMap","Set","HashSet","Optional","Stream","Exception","RuntimeException"],
    def_fn: EMPTY,
    def_type: &["class","interface","enum","record"],
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    quotes: b"\"'",
    triple_quotes: false,
    backtick_newline: false,
    attr_before: b"",
    case_insensitive: false,
    hash_boundary: false,
    hash_attr: false,
    at_meta: true,
    macro_bang: false,
    hash_hex: false,
    shell: false,
};

static CSHARP: Spec = Spec {
    keywords: &["abstract","as","async","await","base","break","case","catch","checked","class","const","continue","default","delegate","do","else","enum","event","explicit","extern","false","finally","fixed","for","foreach","goto","if","implicit","in","interface","internal","is","lock","namespace","new","null","operator","out","override","params","private","protected","public","readonly","ref","return","sealed","sizeof","stackalloc","static","struct","switch","this","throw","true","try","typeof","unchecked","unsafe","using","virtual","void","volatile","while","var","record","get","set"],
    types: &["bool","byte","char","decimal","double","float","int","long","object","sbyte","short","string","uint","ulong","ushort","Task","List","Dictionary","IEnumerable"],
    def_fn: EMPTY,
    def_type: &["class","struct","interface","enum","record","namespace"],
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    quotes: b"\"'",
    triple_quotes: false,
    backtick_newline: false,
    attr_before: b"",
    case_insensitive: false,
    hash_boundary: false,
    hash_attr: false,
    at_meta: true,
    macro_bang: false,
    hash_hex: false,
    shell: false,
};

static KOTLIN: Spec = Spec {
    keywords: &["abstract","actual","annotation","as","break","by","catch","class","companion","const","constructor","continue","crossinline","data","do","else","enum","expect","external","final","finally","for","fun","get","if","import","in","infix","init","inline","inner","interface","internal","is","lateinit","noinline","object","open","operator","out","override","package","private","protected","public","reified","return","sealed","set","super","suspend","tailrec","this","throw","try","typealias","typeof","val","var","vararg","when","while","true","false","null"],
    types: &["Boolean","Byte","Char","Double","Float","Int","Long","Short","String","Unit","Any","Nothing","List","MutableList","Map","MutableMap","Set","Array","IntArray","Sequence","Pair","Triple"],
    def_fn: &["fun"],
    def_type: &["class","interface","object","enum","typealias"],
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    quotes: b"\"'",
    triple_quotes: true,
    backtick_newline: false,
    attr_before: b"",
    case_insensitive: false,
    hash_boundary: false,
    hash_attr: false,
    at_meta: true,
    macro_bang: false,
    hash_hex: false,
    shell: false,
};

static SWIFT: Spec = Spec {
    keywords: &["associatedtype","class","deinit","enum","extension","fileprivate","func","import","init","inout","internal","let","open","operator","private","protocol","public","rethrows","static","struct","subscript","typealias","var","break","case","continue","default","defer","do","else","fallthrough","for","guard","if","in","repeat","return","switch","where","while","as","catch","false","is","nil","super","self","Self","throw","throws","true","try","async","await","some","any"],
    types: &["String","Int","Double","Float","Bool","Character","Array","Dictionary","Set","Optional","Void","Any","AnyObject","Error","Result"],
    def_fn: &["func"],
    def_type: &["class","struct","enum","protocol","extension","typealias","actor"],
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    quotes: b"\"",
    triple_quotes: true,
    backtick_newline: false,
    attr_before: b"",
    case_insensitive: false,
    hash_boundary: false,
    hash_attr: false,
    at_meta: true,
    macro_bang: false,
    hash_hex: false,
    shell: false,
};

static PHP: Spec = Spec {
    keywords: &["abstract","and","array","as","break","callable","case","catch","class","clone","const","continue","declare","default","do","echo","else","elseif","empty","enum","extends","final","finally","fn","for","foreach","function","global","goto","if","implements","include","include_once","instanceof","insteadof","interface","isset","list","match","namespace","new","or","print","private","protected","public","readonly","require","require_once","return","static","switch","throw","trait","try","unset","use","var","while","xor","yield","true","false","null","this"],
    types: &["int","float","string","bool","array","object","mixed","void","never","self","parent","iterable"],
    def_fn: &["function"],
    def_type: &["class","interface","trait","enum","namespace"],
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    quotes: b"\"'",
    triple_quotes: false,
    backtick_newline: false,
    attr_before: b"",
    case_insensitive: false,
    hash_boundary: false,
    hash_attr: false,
    at_meta: false,
    macro_bang: false,
    hash_hex: false,
    shell: false,
};

static RUBY: Spec = Spec {
    keywords: &["alias","and","begin","break","case","class","def","do","else","elsif","end","ensure","false","for","if","in","module","next","nil","not","or","redo","rescue","retry","return","self","super","then","true","undef","unless","until","when","while","yield","require","require_relative","attr_accessor","attr_reader","attr_writer","puts","raise","lambda","proc"],
    types: &["Array","Hash","String","Integer","Float","Symbol","Range","Regexp","Time","File","IO","Object"],
    def_fn: &["def"],
    def_type: &["class","module"],
    line_comments: &["#"],
    block_comment: None,
    quotes: b"\"'",
    triple_quotes: false,
    backtick_newline: false,
    attr_before: b"",
    case_insensitive: false,
    hash_boundary: false,
    hash_attr: false,
    at_meta: false,
    macro_bang: false,
    hash_hex: false,
    shell: false,
};

static LUA: Spec = Spec {
    keywords: &["and","break","do","else","elseif","end","false","for","function","goto","if","in","local","nil","not","or","repeat","return","then","true","until","while"],
    types: &["print","pairs","ipairs","require","type","tostring","tonumber","string","table","math","io","os","pcall","error","select","setmetatable","getmetatable"],
    def_fn: &["function"],
    def_type: EMPTY,
    line_comments: &["--"],
    block_comment: Some(("--[[", "]]")),
    quotes: b"\"'",
    triple_quotes: false,
    backtick_newline: false,
    attr_before: b"",
    case_insensitive: false,
    hash_boundary: false,
    hash_attr: false,
    at_meta: false,
    macro_bang: false,
    hash_hex: false,
    shell: false,
};

static CSS: Spec = Spec {
    keywords: &["important","inherit","initial","unset","none","auto"],
    types: EMPTY,
    def_fn: EMPTY,
    def_type: EMPTY,
    line_comments: EMPTY,
    block_comment: Some(("/*", "*/")),
    quotes: b"\"'",
    triple_quotes: false,
    backtick_newline: false,
    attr_before: b":",
    case_insensitive: true,
    hash_boundary: false,
    hash_attr: false,
    at_meta: false,
    macro_bang: false,
    hash_hex: true,
    shell: false,
};

static YAML: Spec = Spec {
    keywords: &["true","false","null","yes","no","on","off","~"],
    types: EMPTY,
    def_fn: EMPTY,
    def_type: EMPTY,
    line_comments: &["#"],
    block_comment: None,
    quotes: b"\"'",
    triple_quotes: false,
    backtick_newline: false,
    attr_before: b":",
    case_insensitive: false,
    hash_boundary: true,
    hash_attr: false,
    at_meta: false,
    macro_bang: false,
    hash_hex: false,
    shell: false,
};

static TOML: Spec = Spec {
    keywords: &["true", "false"],
    types: EMPTY,
    def_fn: EMPTY,
    def_type: EMPTY,
    line_comments: &["#"],
    block_comment: None,
    quotes: b"\"'",
    triple_quotes: true,
    backtick_newline: false,
    attr_before: b"=",
    case_insensitive: false,
    hash_boundary: false,
    hash_attr: false,
    at_meta: false,
    macro_bang: false,
    hash_hex: false,
    shell: false,
};

static SQL: Spec = Spec {
    keywords: &["select","from","where","insert","into","values","update","set","delete","create","table","drop","alter","add","index","view","join","inner","left","right","outer","on","as","and","or","not","null","is","in","like","between","order","by","group","having","limit","offset","union","all","distinct","primary","key","foreign","references","default","constraint","unique","case","when","then","else","end","begin","commit","rollback","if","exists","int","integer","text","varchar","boolean","date","timestamp","count","sum","avg","min","max"],
    types: EMPTY,
    def_fn: EMPTY,
    def_type: EMPTY,
    line_comments: &["--"],
    block_comment: Some(("/*", "*/")),
    quotes: b"\"'`",
    triple_quotes: false,
    backtick_newline: false,
    attr_before: b"",
    case_insensitive: true,
    hash_boundary: false,
    hash_attr: false,
    at_meta: false,
    macro_bang: false,
    hash_hex: false,
    shell: false,
};

static DOCKERFILE: Spec = Spec {
    keywords: &["from","run","cmd","label","maintainer","expose","env","add","copy","entrypoint","volume","user","workdir","arg","onbuild","stopsignal","healthcheck","shell","as"],
    types: EMPTY,
    def_fn: EMPTY,
    def_type: EMPTY,
    line_comments: &["#"],
    block_comment: None,
    quotes: b"\"'",
    triple_quotes: false,
    backtick_newline: false,
    attr_before: b"",
    case_insensitive: true,
    hash_boundary: true,
    hash_attr: false,
    at_meta: false,
    macro_bang: false,
    hash_hex: false,
    shell: false,
};

fn code_spec(lang: &str) -> Option<&'static Spec> {
    Some(match lang {
        "rust" | "rs" => &RUST,
        "javascript" | "js" | "jsx" | "mjs" | "cjs" => &JS,
        "typescript" | "ts" | "tsx" => &TS,
        "json" | "jsonc" => &JSON,
        "bash" | "sh" | "shell" | "zsh" | "console" | "shellscript" => &BASH,
        "python" | "py" | "python3" => &PYTHON,
        "c" | "h" => &C,
        "cpp" | "c++" | "cc" | "cxx" | "hpp" | "hxx" => &CPP,
        "go" | "golang" => &GO,
        "java" => &JAVA,
        "csharp" | "cs" | "c#" => &CSHARP,
        "kotlin" | "kt" | "kts" => &KOTLIN,
        "swift" => &SWIFT,
        "php" => &PHP,
        "ruby" | "rb" => &RUBY,
        "lua" => &LUA,
        "css" | "scss" | "less" => &CSS,
        "yaml" | "yml" => &YAML,
        "toml" | "ini" => &TOML,
        "sql" | "mysql" | "postgresql" | "postgres" | "sqlite" => &SQL,
        "dockerfile" | "docker" => &DOCKERFILE,
        _ => return None,
    })
}

// ---------- 通用词法扫描 ----------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Expect {
    None,
    Fn,
    Type,
}

fn char_len(s: &str) -> usize {
    s.chars().next().map(|c| c.len_utf8()).unwrap_or(1)
}

fn is_ident_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_' || c == b'$'
}

fn is_ident_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$'
}

fn contains_word(list: &[&str], word: &str, case_insensitive: bool) -> bool {
    if case_insensitive {
        list.iter().any(|w| w.eq_ignore_ascii_case(word))
    } else {
        list.contains(&word)
    }
}

fn next_non_space(b: &[u8], mut j: usize) -> Option<(usize, u8)> {
    while j < b.len() && matches!(b[j], b' ' | b'\t' | b'\n' | b'\r') {
        j += 1;
    }
    (j < b.len()).then(|| (j, b[j]))
}

fn prev_is_ident(b: &[u8], i: usize) -> bool {
    i > 0 && (b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_')
}

fn at_token_start(b: &[u8], i: usize) -> bool {
    i == 0
        || b[i - 1].is_ascii_whitespace()
        || matches!(b[i - 1], b';' | b'(' | b'|' | b'&' | b'{' | b',')
}

fn at_command_pos(b: &[u8], i: usize) -> bool {
    let mut k = i;
    while k > 0 && matches!(b[k - 1], b' ' | b'\t') {
        k -= 1;
    }
    k == 0 || matches!(b[k - 1], b'\n' | b'|' | b';' | b'&' | b'(')
}

fn scan_code(text: &str, spec: &Spec, out: &mut Vec<Token>) {
    let b = text.as_bytes();
    let n = b.len();
    let mut i = 0;
    let mut expect = Expect::None;

    while i < n {
        let c = b[i];

        // 块注释
        if let Some((open, close)) = spec.block_comment {
            if text[i..].starts_with(open) {
                let end = text[i + open.len()..]
                    .find(close)
                    .map(|p| i + open.len() + p + close.len())
                    .unwrap_or(n);
                push_token(out, i, end, Kind::Comment);
                i = end;
                continue;
            }
        }

        // 行注释
        if let Some(lc) = spec.line_comments.iter().find(|lc| text[i..].starts_with(**lc)) {
            let hash = lc.as_bytes()[0] == b'#';
            let is_rust_attr = spec.hash_attr
                && hash
                && (text[i..].starts_with("#[") || text[i..].starts_with("#!["));
            let boundary_ok = !hash || !spec.hash_boundary || at_token_start(b, i);
            if boundary_ok && !is_rust_attr {
                let end = text[i..].find('\n').map(|p| i + p).unwrap_or(n);
                push_token(out, i, end, Kind::Comment);
                i = end;
                continue;
            }
        }

        // Rust 属性 #[...] / #![...]
        if spec.hash_attr && (text[i..].starts_with("#[") || text[i..].starts_with("#![")) {
            let mut j = i + 1;
            let mut depth = 0i32;
            while j < n {
                match b[j] {
                    b'[' => depth += 1,
                    b']' => {
                        depth -= 1;
                        if depth == 0 {
                            j += 1;
                            break;
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
            push_token(out, i, j, Kind::Meta);
            i = j;
            continue;
        }

        // 装饰器 / 属性 @name
        if spec.at_meta && c == b'@' && i + 1 < n && is_ident_start(b[i + 1]) {
            let mut j = i + 1;
            while j < n && is_ident_char(b[j]) {
                j += 1;
            }
            push_token(out, i, j, Kind::Meta);
            i = j;
            continue;
        }

        // 字符串
        if spec.quotes.contains(&c) {
            let triple = spec.triple_quotes
                && matches!(c, b'"' | b'\'')
                && i + 2 < n
                && b[i + 1] == c
                && b[i + 2] == c;
            let mut j = if triple { i + 3 } else { i + 1 };
            let allow_newline = triple || (c == b'`' && spec.backtick_newline);
            while j < n {
                let ch = b[j];
                if ch == b'\\' {
                    j += 1;
                    if j < n {
                        j += char_len(&text[j..]);
                    }
                    continue;
                }
                if triple {
                    if ch == c && j + 2 < n && b[j + 1] == c && b[j + 2] == c {
                        j += 3;
                        break;
                    }
                } else if ch == c {
                    j += 1;
                    break;
                }
                if ch == b'\n' && !allow_newline {
                    break;
                }
                j += char_len(&text[j..]);
            }
            let mut kind = Kind::String;
            if !spec.attr_before.is_empty() && !triple {
                if let Some((_, ch)) = next_non_space(b, j) {
                    if spec.attr_before.contains(&ch) {
                        kind = Kind::Number;
                    }
                }
            }
            push_token(out, i, j, kind);
            i = j;
            continue;
        }

        // 数字
        if c.is_ascii_digit()
            || (c == b'.' && i + 1 < n && b[i + 1].is_ascii_digit() && !prev_is_ident(b, i))
        {
            let mut j = i;
            if c == b'0' && j + 1 < n && matches!(b[j + 1], b'x' | b'X' | b'b' | b'B' | b'o' | b'O') {
                j += 2;
                while j < n && (b[j].is_ascii_hexdigit() || b[j] == b'_') {
                    j += 1;
                }
            } else {
                while j < n {
                    let ch = b[j];
                    if ch.is_ascii_alphanumeric() || ch == b'.' || ch == b'_' {
                        j += 1;
                    } else if (ch == b'+' || ch == b'-') && j > i && matches!(b[j - 1], b'e' | b'E') {
                        j += 1;
                    } else {
                        break;
                    }
                }
            }
            push_token(out, i, j, Kind::Number);
            i = j;
            continue;
        }

        // CSS 十六进制颜色
        if spec.hash_hex && c == b'#' && i + 1 < n && b[i + 1].is_ascii_hexdigit() {
            let mut j = i + 1;
            while j < n && b[j].is_ascii_hexdigit() {
                j += 1;
            }
            push_token(out, i, j, Kind::Number);
            i = j;
            continue;
        }

        // Shell 变量 $VAR / ${VAR}
        if spec.shell && c == b'$' && i + 1 < n {
            let mut j = i + 1;
            let mut ok = true;
            if b[j] == b'{' {
                j = text[j..].find('}').map(|p| j + p + 1).unwrap_or(n);
            } else if b[j] == b'(' {
                ok = false;
            } else if b[j].is_ascii_digit() || matches!(b[j], b'@' | b'*' | b'#' | b'?' | b'$' | b'!') {
                j += 1;
            } else {
                while j < n && is_ident_char(b[j]) {
                    j += 1;
                }
                ok = j > i + 1;
            }
            if ok && j > i + 1 {
                push_token(out, i, j, Kind::Number);
                i = j;
                continue;
            }
        }

        // 标识符 / 关键字
        if is_ident_start(c) {
            let mut j = i;
            while j < n && is_ident_char(b[j]) {
                j += 1;
            }
            let word = &text[i..j];
            let mut kind = Kind::Text;
            match expect {
                Expect::Fn => {
                    kind = Kind::Function;
                    expect = Expect::None;
                }
                Expect::Type => {
                    kind = Kind::Type;
                    expect = Expect::None;
                }
                Expect::None => {
                    if contains_word(spec.keywords, word, spec.case_insensitive) {
                        kind = Kind::Keyword;
                        if contains_word(spec.def_fn, word, false) {
                            expect = Expect::Fn;
                        } else if contains_word(spec.def_type, word, false) {
                            expect = Expect::Type;
                        }
                    } else if contains_word(spec.types, word, spec.case_insensitive) {
                        kind = Kind::Type;
                    } else if spec.macro_bang && j < n && b[j] == b'!' {
                        kind = Kind::Function;
                    } else if next_non_space(b, j).is_some_and(|(_, ch)| ch == b'(') {
                        kind = Kind::Function;
                    } else if !spec.attr_before.is_empty()
                        && next_non_space(b, j).is_some_and(|(_, ch)| spec.attr_before.contains(&ch))
                    {
                        kind = Kind::Number;
                    } else if spec.shell && at_command_pos(b, i) {
                        kind = Kind::Function;
                    }
                }
            }
            if kind != Kind::Text {
                push_token(out, i, j, kind);
            }
            i = j;
            continue;
        }

        i += char_len(&text[i..]);
    }
}

// ---------- HTML / XML ----------

fn scan_html(text: &str, out: &mut Vec<Token>) {
    let b = text.as_bytes();
    let n = b.len();
    let mut i = 0;
    while i < n {
        if b[i] == b'<' {
            if text[i..].starts_with("<!--") {
                let end = text[i + 4..]
                    .find("-->")
                    .map(|p| i + 4 + p + 3)
                    .unwrap_or(n);
                push_token(out, i, end, Kind::Comment);
                i = end;
                continue;
            }
            let mut j = i + 1;
            while j < n && !b[j].is_ascii_alphanumeric() && !matches!(b[j], b'>' | b'/' | b'!' | b'?') {
                j += char_len(&text[j..]);
            }
            // 跳过 '/', '!', '?'
            while j < n && matches!(b[j], b'/' | b'!' | b'?') {
                j += 1;
            }
            let name_end_start = j;
            while j < n && (b[j].is_ascii_alphanumeric() || matches!(b[j], b'_' | b'-' | b':' | b'.')) {
                j += 1;
            }
            if j > name_end_start {
                push_token(out, i, j, Kind::Tag);
                while j < n && b[j] != b'>' {
                    let ch = b[j];
                    if ch == b'"' || ch == b'\'' {
                        let mut k = j + 1;
                        while k < n && b[k] != ch {
                            k += char_len(&text[k..]);
                        }
                        if k < n {
                            k += 1;
                        }
                        push_token(out, j, k, Kind::String);
                        j = k;
                    } else if is_ident_start(ch) || ch == b'-' || ch == b':' {
                        let k0 = j;
                        let mut k = j;
                        while k < n && (is_ident_char(b[k]) || matches!(b[k], b'-' | b':' | b'.')) {
                            k += 1;
                        }
                        push_token(out, k0, k, Kind::Number);
                        j = k;
                    } else {
                        j += char_len(&text[j..]);
                    }
                }
                if j < n {
                    push_token(out, j, j + 1, Kind::Tag);
                    j += 1;
                }
                i = j;
                continue;
            }
        }
        i += char_len(&text[i..]);
    }
}

// ---------- Diff ----------

fn scan_diff(text: &str, out: &mut Vec<Token>) {
    let mut pos = 0;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\n', '\r']);
        let kind = if trimmed.starts_with("+++")
            || trimmed.starts_with("---")
            || trimmed.starts_with("diff ")
            || trimmed.starts_with("index ")
        {
            Some(Kind::Comment)
        } else if trimmed.starts_with('+') {
            Some(Kind::Tag)
        } else if trimmed.starts_with('-') {
            Some(Kind::Keyword)
        } else if trimmed.starts_with("@@") {
            Some(Kind::Function)
        } else {
            None
        };
        if let Some(kind) = kind {
            push_token(out, pos, pos + trimmed.len(), kind);
        }
        pos += line.len();
    }
}

// ---------- Markdown ----------

fn scan_markdown(text: &str, out: &mut Vec<Token>) {
    let mut pos = 0;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        let body = trimmed.trim_end_matches(['\n', '\r']);
        let start = pos + (line.len() - trimmed.len());
        if trimmed.starts_with('#') {
            push_token(out, start, start + body.len(), Kind::Function);
        } else if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            push_token(out, pos, start + body.len(), Kind::Comment);
        } else {
            let b = line.as_bytes();
            let mut i = 0;
            while i < b.len() {
                if b[i] == b'`' {
                    let mut j = i + 1;
                    while j < b.len() && b[j] != b'`' {
                        j += char_len(&line[j..]);
                    }
                    let end = if j < b.len() { j + 1 } else { b.len() };
                    push_token(out, pos + i, pos + end, Kind::String);
                    i = end;
                } else {
                    i += char_len(&line[i..]);
                }
            }
        }
        pos += line.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(text: &str, lang: &str) -> LayoutJob {
        highlight_job(
            text,
            lang,
            false,
            FontId::monospace(13.0),
            Color32::from_rgb(0x1f, 0x23, 0x28),
        )
    }

    fn color_of<'a>(job: &'a LayoutJob, needle: &str) -> Option<Color32> {
        job.sections
            .iter()
            .find(|s| &job.text[s.byte_range.clone()] == needle)
            .map(|s| s.format.color)
    }

    fn colors() -> Colors {
        Colors::new(false, Color32::BLACK)
    }

    #[test]
    fn sections_cover_text_without_loss() {
        let src = "# 注释\nfn foo(x: &Path) -> bool { \"中文\" } // tail\n";
        let j = job(src, "rust");
        assert_eq!(j.text, src);
        let joined: String = j
            .sections
            .iter()
            .map(|s| &j.text[s.byte_range.clone()])
            .collect();
        assert_eq!(joined, src);
    }

    #[test]
    fn rust_tokens() {
        let src = "fn is_markdown(path: &Path) -> bool {}";
        let j = job(src, "rust");
        let c = colors();
        assert_eq!(color_of(&j, "fn"), Some(c.keyword));
        assert_eq!(color_of(&j, "is_markdown"), Some(c.function));
        assert_eq!(color_of(&j, "Path"), Some(c.ty));
    }

    #[test]
    fn javascript_tokens() {
        let src = "const SAVE_DELAY = 600;\nfunction debounceSave(a) { return null; }";
        let j = job(src, "javascript");
        let c = colors();
        assert_eq!(color_of(&j, "const"), Some(c.keyword));
        assert_eq!(color_of(&j, "600"), Some(c.number));
        assert_eq!(color_of(&j, "debounceSave"), Some(c.function));
        assert_eq!(color_of(&j, "null"), Some(c.keyword));
    }

    #[test]
    fn bash_tokens() {
        let src = "# 开发模式\npnpm tauri dev\n$HOME ${USER}";
        let j = job(src, "bash");
        let c = colors();
        assert_eq!(color_of(&j, "# 开发模式"), Some(c.comment));
        assert_eq!(color_of(&j, "pnpm"), Some(c.function));
        assert_eq!(color_of(&j, "$HOME"), Some(c.number));
    }

    #[test]
    fn json_tokens() {
        let src = "{\n  \"productName\": \"MyViewer\",\n  \"count\": 3,\n  \"ok\": true\n}";
        let j = job(src, "json");
        let c = colors();
        assert_eq!(color_of(&j, "\"productName\""), Some(c.number));
        assert_eq!(color_of(&j, "\"MyViewer\""), Some(c.string));
        assert_eq!(color_of(&j, "3"), Some(c.number));
        assert_eq!(color_of(&j, "true"), Some(c.keyword));
    }

    #[test]
    fn html_and_diff_tokens() {
        let j = job("<a href=\"x\">hi</a>", "html");
        assert_eq!(color_of(&j, "<a"), Some(colors().tag));
        assert_eq!(color_of(&j, "\"x\""), Some(colors().string));

        let j = job("+add\n-del\n@@ hunk", "diff");
        assert_eq!(color_of(&j, "+add"), Some(colors().tag));
        assert_eq!(color_of(&j, "-del"), Some(colors().keyword));
        assert_eq!(color_of(&j, "@@ hunk"), Some(colors().function));
    }

    #[test]
    fn unknown_language_is_plain() {
        let j = job("some text", "brainfuck");
        assert_eq!(j.text, "some text");
        assert_eq!(j.sections.len(), 1);
    }

    #[test]
    fn html_with_at_sign_terminates_and_covers_text() {
        // 属性里的 '@'（如 Vue 的 @click、邮箱文本）曾导致 scan_html 死循环
        for src in ["<div @click=\"x\">hi</div>", "<user@example.com>", "<a @b-c:d.e>"] {
            for lang in ["html", "vue", "xml"] {
                let j = job(src, lang);
                assert_eq!(j.text, src);
                let joined: String = j
                    .sections
                    .iter()
                    .map(|s| &j.text[s.byte_range.clone()])
                    .collect();
                assert_eq!(joined, src, "lang={lang} src={src}");
            }
        }
    }
}
