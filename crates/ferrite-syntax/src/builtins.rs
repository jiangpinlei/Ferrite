//! Built-in language definitions.
//!
//! Word lists are intentionally pragmatic rather than exhaustive: they cover
//! the constructs users see most often in each language. External language
//! packs can add new languages or extend the registry at runtime.
//!
//! Definitions also carry the per-language editor profile: preferred
//! indentation width, whether indentation uses tabs, and the folding strategy.

use crate::language::{BlockComment, FoldStyle, LanguageDefinition, LanguageFlavor};

fn language(id: &str, name: &str, extensions: &[&str]) -> LanguageDefinition {
    LanguageDefinition {
        id: id.to_owned(),
        name: name.to_owned(),
        extensions: extensions.iter().map(|ext| (*ext).to_owned()).collect(),
        ..LanguageDefinition::default()
    }
}

fn words(list: &str) -> Vec<String> {
    list.split_whitespace().map(str::to_owned).collect()
}

fn delims(list: &[&str]) -> Vec<String> {
    list.iter().map(|item| (*item).to_owned()).collect()
}

fn line_comments(list: &[&str]) -> Vec<String> {
    list.iter().map(|item| (*item).to_owned()).collect()
}

fn block_comment(start: &str, end: &str, nested: bool) -> Option<BlockComment> {
    Some(BlockComment {
        start: start.to_owned(),
        end: end.to_owned(),
        nested,
    })
}

fn filenames(list: &[&str]) -> Vec<String> {
    list.iter().map(|item| (*item).to_owned()).collect()
}

/// Returns every built-in language definition.
#[must_use]
pub fn definitions() -> Vec<LanguageDefinition> {
    vec![
        plain_text(),
        rust(),
        c(),
        cpp(),
        csharp(),
        python(),
        javascript(),
        typescript(),
        json(),
        toml(),
        markdown(),
        html(),
        xml(),
        css(),
        go(),
        java(),
        kotlin(),
        swift(),
        ruby(),
        php(),
        lua(),
        shell(),
        powershell(),
        batch(),
        sql(),
        yaml(),
        ini(),
        diff(),
        dockerfile(),
        makefile(),
    ]
}

fn plain_text() -> LanguageDefinition {
    let mut def = language("plain", "Plain Text", &[]);
    def.flavor = LanguageFlavor::Plain;
    def.fold = FoldStyle::None;
    def
}

fn rust() -> LanguageDefinition {
    let mut def = language("rust", "Rust", &["rs"]);
    def.line_comments = line_comments(&["//"]);
    def.block_comment = block_comment("/*", "*/", true);
    def.string_delimiters = delims(&["\"", "'"]);
    def.keywords = words(
        "as async await break const continue crate dyn else enum extern fn for if impl in let loop \
         match mod move mut pub ref return self Self static struct super trait type unsafe use \
         where while yield union default macro_rules",
    );
    def.types = words(
        "i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize f32 f64 bool char str String Vec \
         Option Result Box Rc Arc Cell RefCell HashMap HashSet BTreeMap BTreeSet VecDeque Cow Path \
         PathBuf OsString OsStr CString Ordering PhantomData Pin",
    );
    def.constants = words("true false None Some Ok Err");
    def.builtins = words(
        "println print eprintln format vec panic assert assert_eq assert_ne debug_assert todo \
         unimplemented unreachable matches write writeln include_str include_bytes env option_env \
         cfg compile_error line file module_path stringify concat",
    );
    def.indent_width = Some(4);
    def
}

fn c() -> LanguageDefinition {
    let mut def = language("c", "C", &["c", "h"]);
    def.line_comments = line_comments(&["//"]);
    def.block_comment = block_comment("/*", "*/", false);
    def.string_delimiters = delims(&["\"", "'"]);
    def.keywords = words(
        "auto break case const continue default do else enum extern for goto if inline int long \
         register restrict return short signed sizeof static struct switch typedef union unsigned \
         void volatile while _Bool _Complex _Atomic _Generic _Noreturn",
    );
    def.types = words(
        "char short int long float double signed unsigned size_t ssize_t ptrdiff_t int8_t int16_t \
         int32_t int64_t uint8_t uint16_t uint32_t uint64_t bool FILE",
    );
    def.constants = words("NULL true false EOF");
    def.builtins = words(
        "printf fprintf sprintf snprintf scanf malloc calloc realloc free memcpy memmove memset \
         strlen strcpy strncpy strcmp strncmp fopen fclose fread fwrite exit abort assert",
    );
    def.indent_width = Some(4);
    def
}

fn cpp() -> LanguageDefinition {
    let mut def = language("cpp", "C++", &["cpp", "cc", "cxx", "hpp", "hh", "hxx"]);
    def.line_comments = line_comments(&["//"]);
    def.block_comment = block_comment("/*", "*/", false);
    def.string_delimiters = delims(&["\"", "'"]);
    def.keywords = words(
        "alignas alignof and and_eq asm auto bitand bitor bool break case catch char char8_t \
         char16_t char32_t class compl concept const consteval constexpr constinit const_cast \
         continue co_await co_return co_yield decltype default delete do double dynamic_cast else \
         enum explicit export extern float for friend goto if inline int long mutable namespace \
         new noexcept not not_eq operator or or_eq private protected public register \
         reinterpret_cast requires return short signed sizeof static static_assert static_cast \
         struct switch template this thread_local throw try typedef typeid typename union \
         unsigned using virtual void volatile wchar_t while xor xor_eq",
    );
    def.types = words(
        "std string wstring vector map unordered_map set unordered_set unique_ptr shared_ptr \
         optional variant size_t ptrdiff_t int8_t int16_t int32_t int64_t uint8_t uint16_t \
         uint32_t uint64_t",
    );
    def.constants = words("true false nullptr");
    def.builtins = words(
        "cout cin cerr endl printf move forward make_unique make_shared make_pair swap sort \
         find begin end",
    );
    def.indent_width = Some(4);
    def
}

fn csharp() -> LanguageDefinition {
    let mut def = language("csharp", "C#", &["cs", "csx", "razor"]);
    def.line_comments = line_comments(&["//"]);
    def.block_comment = block_comment("/*", "*/", false);
    def.string_delimiters = delims(&["\"", "'"]);
    def.keywords = words(
        "abstract as base break case catch checked class const continue default delegate do else \
         enum event explicit extern finally fixed for foreach goto if implicit in interface \
         internal is lock namespace new operator out override params private protected public \
         readonly ref return sealed sizeof stackalloc static struct switch this throw try typeof \
         unchecked unsafe using virtual void volatile while async await get set init record \
         required with yield var",
    );
    def.types = words(
        "bool byte char decimal double dynamic float int long object sbyte short string uint ulong \
         ushort void Task List Dictionary HashSet IEnumerable IList Array Span Memory Random \
         StringBuilder DateTime TimeSpan Guid Exception",
    );
    def.constants = words("true false null");
    def.builtins =
        words("Console WriteLine ReadLine ToString Parse TryParse Format Math Linq Enumerable");
    def.indent_width = Some(4);
    def
}

fn python() -> LanguageDefinition {
    let mut def = language("python", "Python", &["py", "pyw", "pyi", "pyx"]);
    def.line_comments = line_comments(&["#"]);
    def.string_delimiters = delims(&["\"", "'"]);
    def.triple_quotes = true;
    def.keywords = words(
        "and as assert async await break class continue def del elif else except finally for \
         from global if import in is lambda nonlocal not or pass raise return try while with \
         yield match case",
    );
    def.types = words(
        "int float complex str bytes bool list dict set tuple frozenset object type range \
         memoryview bytearray",
    );
    def.constants = words("True False None Ellipsis NotImplemented");
    def.builtins = words(
        "print len open input enumerate zip map filter sum min max sorted reversed any all abs \
         round isinstance issubclass hasattr getattr setattr super property staticmethod \
         classmethod repr id hash iter next format vars dir help exit",
    );
    def.fold = FoldStyle::Indent;
    def.indent_width = Some(4);
    def
}

fn javascript() -> LanguageDefinition {
    let mut def = language(
        "javascript",
        "JavaScript",
        &["js", "mjs", "cjs", "jsx", "es6", "es"],
    );
    def.line_comments = line_comments(&["//"]);
    def.block_comment = block_comment("/*", "*/", false);
    def.string_delimiters = delims(&["\"", "'", "`"]);
    def.keywords = words(
        "as async await break case catch class const continue debugger default delete do else \
         export extends finally for from function get if import in instanceof let new of return \
         set static super switch this throw try typeof var void while with yield",
    );
    def.types = words(
        "Array Object String Number Boolean Symbol BigInt Promise Map Set WeakMap WeakSet Date \
         RegExp Error TypeError JSON Math",
    );
    def.constants = words("true false null undefined NaN Infinity");
    def.builtins = words(
        "console parseInt parseFloat isNaN isFinite encodeURIComponent decodeURIComponent \
         setTimeout setInterval clearTimeout clearInterval fetch require",
    );
    def.indent_width = Some(2);
    def
}

fn typescript() -> LanguageDefinition {
    let mut def = language("typescript", "TypeScript", &["ts", "tsx", "mts", "cts"]);
    def.line_comments = line_comments(&["//"]);
    def.block_comment = block_comment("/*", "*/", false);
    def.string_delimiters = delims(&["\"", "'", "`"]);
    def.keywords = words(
        "abstract as asserts async await break case catch class const constructor continue \
         debugger declare default delete do else enum export extends finally for from function \
         get if implements import in infer instanceof interface is keyof let module namespace \
         new of override private protected public readonly return satisfies set static super \
         switch this throw try type typeof var void while with yield",
    );
    def.types = words(
        "string number boolean any unknown never void object symbol bigint Array Object String \
         Number Boolean Promise Map Set Record Partial Required Readonly Pick Omit Date RegExp \
         Error",
    );
    def.constants = words("true false null undefined NaN Infinity");
    def.builtins = words("console parseInt parseFloat JSON Math isNaN fetch require");
    def.indent_width = Some(2);
    def
}

fn json() -> LanguageDefinition {
    let mut def = language(
        "json",
        "JSON",
        &[
            "json",
            "jsonc",
            "json5",
            "jsonl",
            "ndjson",
            "geojson",
            "topojson",
            "webmanifest",
            "har",
            "avsc",
            "ipynb",
            "mcmeta",
            "code-workspace",
            "map",
            "jsonld",
        ],
    );
    def.filenames = filenames(&[
        ".eslintrc",
        ".prettierrc",
        ".babelrc",
        ".swcrc",
        ".jshintrc",
        ".stylelintrc",
        ".bowerrc",
        "composer.lock",
        "deno.lock",
    ]);
    // Comments are accepted so JSONC/JSON5 files highlight and fold correctly;
    // plain JSON never contains them outside strings.
    def.line_comments = line_comments(&["//"]);
    def.block_comment = block_comment("/*", "*/", false);
    def.string_delimiters = delims(&["\"", "'"]);
    def.constants = words("true false null");
    def.indent_width = Some(2);
    def.fold = FoldStyle::Brace;
    def
}

fn toml() -> LanguageDefinition {
    let mut def = language("toml", "TOML", &["toml", "tml"]);
    def.filenames = filenames(&["Cargo.lock", "Pipfile", "poetry.lock"]);
    def.line_comments = line_comments(&["#"]);
    def.string_delimiters = delims(&["\"", "'"]);
    def.constants = words("true false");
    def.indent_width = Some(2);
    def.fold = FoldStyle::Indent;
    def
}

fn markdown() -> LanguageDefinition {
    let mut def = language("markdown", "Markdown", &["md", "markdown", "mdx"]);
    def.filenames = filenames(&["README", "CHANGELOG", "CHANGES", "LICENSE.md"]);
    def.flavor = LanguageFlavor::Markdown;
    def.indent_width = Some(2);
    def.fold = FoldStyle::Markdown;
    def
}

fn html() -> LanguageDefinition {
    let mut def = language(
        "html",
        "HTML",
        &[
            "html", "htm", "xhtml", "vue", "svelte", "astro", "hbs", "ejs",
        ],
    );
    def.flavor = LanguageFlavor::Markup;
    def.block_comment = block_comment("<!--", "-->", false);
    def.indent_width = Some(2);
    def.fold = FoldStyle::Markup;
    def
}

fn xml() -> LanguageDefinition {
    let mut def = language(
        "xml",
        "XML",
        &[
            "xml", "xsd", "xsl", "xslt", "svg", "plist", "csproj", "xaml", "props", "targets",
            "resx", "nuspec", "rss", "atom", "wsdl", "pom",
        ],
    );
    def.flavor = LanguageFlavor::Markup;
    def.block_comment = block_comment("<!--", "-->", false);
    def.indent_width = Some(2);
    def.fold = FoldStyle::Markup;
    def
}

fn css() -> LanguageDefinition {
    let mut def = language("css", "CSS", &["css", "scss", "less", "sass"]);
    def.line_comments = line_comments(&["//"]);
    def.block_comment = block_comment("/*", "*/", false);
    def.string_delimiters = delims(&["\"", "'"]);
    def.indent_width = Some(2);
    def
}

fn go() -> LanguageDefinition {
    let mut def = language("go", "Go", &["go"]);
    def.line_comments = line_comments(&["//"]);
    def.block_comment = block_comment("/*", "*/", false);
    def.string_delimiters = delims(&["\"", "'", "`"]);
    def.keywords = words(
        "break default func interface select case defer go map struct chan else goto package \
         switch const fallthrough if range type continue for import return var",
    );
    def.types = words(
        "bool byte complex64 complex128 error float32 float64 int int8 int16 int32 int64 rune \
         string uint uint8 uint16 uint32 uint64 uintptr any comparable",
    );
    def.constants = words("true false iota nil");
    def.builtins = words(
        "append cap close complex copy delete imag len make new panic print println real recover",
    );
    def.indent_width = Some(4);
    def.indent_with_tabs = true;
    def
}

fn java() -> LanguageDefinition {
    let mut def = language("java", "Java", &["java"]);
    def.line_comments = line_comments(&["//"]);
    def.block_comment = block_comment("/*", "*/", false);
    def.string_delimiters = delims(&["\"", "'"]);
    def.keywords = words(
        "abstract assert break case catch class const continue default do else enum extends \
         final finally for goto if implements import instanceof interface native new package \
         private protected public return static strictfp super switch synchronized this throw \
         throws transient try volatile while var record sealed permits yield",
    );
    def.types = words(
        "boolean byte char double float int long short void String Object Integer Long Double \
         Float Boolean Character Byte Short List Map Set ArrayList HashMap HashSet Optional \
         Stream",
    );
    def.constants = words("true false null");
    def.builtins = words("System out println print printf valueOf parseInt format");
    def.indent_width = Some(4);
    def
}

fn kotlin() -> LanguageDefinition {
    let mut def = language("kotlin", "Kotlin", &["kt", "kts", "gradle"]);
    def.line_comments = line_comments(&["//"]);
    def.block_comment = block_comment("/*", "*/", true);
    def.string_delimiters = delims(&["\"", "'"]);
    def.keywords = words(
        "as break class continue do else false for fun if in interface is null object package \
         return super this throw true try typealias typeof val var when while by catch \
         constructor delegate dynamic field file finally get import init param property receiver \
         set setparam where actual abstract annotation companion const crossinline data enum \
         expect external final infix inline inner internal lateinit noinline open operator \
         out override private protected public reified sealed suspend tailrec vararg",
    );
    def.types = words(
        "Any Boolean Byte Char Double Float Int Long Short String Unit Nothing List MutableList \
         Map MutableMap Set MutableSet Array IntArray Sequence Pair Triple",
    );
    def.builtins = words(
        "println print listOf mapOf setOf mutableListOf arrayOf require check let run apply \
         also with lazy",
    );
    def.indent_width = Some(4);
    def
}

fn swift() -> LanguageDefinition {
    let mut def = language("swift", "Swift", &["swift"]);
    def.line_comments = line_comments(&["//"]);
    def.block_comment = block_comment("/*", "*/", true);
    def.string_delimiters = delims(&["\""]);
    def.keywords = words(
        "associatedtype class deinit enum extension func import init inout internal let operator \
         private protocol public static struct subscript typealias var break case continue \
         default defer do else fallthrough for guard if in repeat return switch where while as \
         catch false is nil rethrows super self Self throw throws true try async await actor \
         some any mutating nonmutating final override lazy weak unowned required convenience",
    );
    def.types = words(
        "Int Int8 Int16 Int32 Int64 UInt UInt8 UInt16 UInt32 UInt64 Float Double Bool String \
         Character Array Dictionary Set Optional Result Void Any Error",
    );
    def.constants = words("true false nil");
    def.builtins = words(
        "print debugPrint dump abs min max map filter reduce sorted contains append count \
         isEmpty first last",
    );
    def.indent_width = Some(4);
    def
}

fn ruby() -> LanguageDefinition {
    let mut def = language("ruby", "Ruby", &["rb", "rake", "gemspec", "ru"]);
    def.filenames = filenames(&["Rakefile", "Gemfile", "Vagrantfile"]);
    def.line_comments = line_comments(&["#"]);
    def.string_delimiters = delims(&["\"", "'"]);
    def.keywords = words(
        "alias and begin break case class def defined do else elsif end ensure false for if in \
         module next nil not or redo rescue retry return self super then true undef unless until \
         when while yield require require_relative attr_accessor attr_reader attr_writer",
    );
    def.types = words(
        "String Integer Float Array Hash Symbol Range Regexp Time Struct Module Class Object \
         Proc Numeric",
    );
    def.constants = words("true false nil");
    def.builtins = words(
        "puts print p raise loop each map select reject reduce inject sort new to_s to_i to_f \
         to_sym to_a length size",
    );
    def.indent_width = Some(2);
    def
}

fn php() -> LanguageDefinition {
    let mut def = language("php", "PHP", &["php", "phtml", "php3", "php4", "php5"]);
    def.line_comments = line_comments(&["//", "#"]);
    def.block_comment = block_comment("/*", "*/", false);
    def.string_delimiters = delims(&["\"", "'"]);
    def.case_insensitive = true;
    def.keywords = words(
        "abstract and array as break callable case catch class clone const continue declare \
         default die do echo elseif else empty enddeclare endfor endforeach endif endswitch \
         endwhile eval exit extends final finally fn for foreach function global goto if \
         implements include include_once instanceof insteadof interface isset list match \
         namespace new or print private protected public require require_once return static \
         switch throw trait try unset use var while xor yield readonly enum",
    );
    def.types = words(
        "int integer float double string bool boolean array object callable iterable mixed void \
         null self parent static",
    );
    def.constants = words("true false null TRUE FALSE NULL");
    def.builtins = words(
        "strlen count array_map array_filter array_keys array_values implode explode sprintf \
         printf json_encode json_decode var_dump print_r isset unset function",
    );
    def.indent_width = Some(4);
    def
}

fn lua() -> LanguageDefinition {
    let mut def = language("lua", "Lua", &["lua"]);
    def.line_comments = line_comments(&["--"]);
    def.string_delimiters = delims(&["\"", "'"]);
    def.keywords = words(
        "and break do else elseif end false for function goto if in local nil not or repeat \
         return then true until while",
    );
    def.types = words("string number boolean table function thread userdata nil");
    def.builtins = words(
        "print pairs ipairs next type tostring tonumber pcall error assert require setmetatable \
         getmetatable select unpack rawget rawset",
    );
    def.fold = FoldStyle::Indent;
    def.indent_width = Some(2);
    def
}

fn shell() -> LanguageDefinition {
    let mut def = language("shell", "Shell", &["sh", "bash", "zsh", "ksh", "fish"]);
    def.filenames = filenames(&[
        ".bashrc",
        ".zshrc",
        ".profile",
        ".bash_profile",
        ".zprofile",
        "PKGBUILD",
    ]);
    def.line_comments = line_comments(&["#"]);
    def.string_delimiters = delims(&["\"", "'"]);
    def.keywords =
        words("if then else elif fi for in do done case esac while until function select time");
    def.constants = words("true false");
    def.builtins = words(
        "echo printf cd pwd export local readonly unset set source alias unalias read test grep \
         sed awk find xargs cat ls cp mv rm mkdir chmod chown curl wget git cargo exit return \
         shift",
    );
    def.indent_width = Some(2);
    def
}

fn powershell() -> LanguageDefinition {
    let mut def = language("powershell", "PowerShell", &["ps1", "psm1", "psd1"]);
    def.line_comments = line_comments(&["#"]);
    def.block_comment = block_comment("<#", "#>", false);
    def.string_delimiters = delims(&["\"", "'"]);
    def.case_insensitive = true;
    def.keywords = words(
        "begin break catch class continue data define do dynamicparam else elseif end enum \
         exit filter finally for foreach from function hidden if in param process return \
         switch throw trap try until using var while workflow",
    );
    def.types = words(
        "string int long bool byte char decimal double float object array hashtable pscustomobject \
         void scriptblock switch",
    );
    def.constants = words("true false null");
    def.builtins = words(
        "Write-Host Write-Output Get-ChildItem Get-Content Set-Content Select-Object Where-Object \
         ForEach-Object Measure-Object Sort-Object ConvertFrom-Json ConvertTo-Json",
    );
    def.indent_width = Some(4);
    def
}

fn batch() -> LanguageDefinition {
    let mut def = language("batch", "Batch", &["bat", "cmd"]);
    def.line_comments = line_comments(&["::", "REM "]);
    def.string_delimiters = delims(&["\""]);
    def.case_insensitive = true;
    def.keywords = words(
        "echo set if else for in do goto call exit setlocal endlocal shift pause choice start \
         title cls cd pushd popd not exist defined errorlevel enabledelayedexpansion",
    );
    def.constants = words("true false");
    def.builtins = words("copy move del ren mkdir rmdir type find findstr taskkill");
    def.indent_width = Some(4);
    def
}

fn sql() -> LanguageDefinition {
    let mut def = language("sql", "SQL", &["sql"]);
    def.line_comments = line_comments(&["--"]);
    def.block_comment = block_comment("/*", "*/", false);
    def.string_delimiters = delims(&["'", "\""]);
    def.case_insensitive = true;
    def.keywords = words(
        "select from where insert into values update set delete create table alter drop index \
         view join inner left right outer full on group by order having limit offset union all \
         distinct as and or not null is in like between exists case when then else end primary \
         key foreign references default constraint unique check begin commit rollback \
         transaction grant revoke with returning asc desc",
    );
    def.types = words(
        "int integer bigint smallint tinyint varchar char text date time timestamp datetime \
         boolean decimal numeric float double real blob json uuid",
    );
    def.constants = words("null true false");
    def.builtins = words(
        "count sum avg min max coalesce cast now lower upper length substring trim round concat",
    );
    def.indent_width = Some(2);
    def.fold = FoldStyle::Brace;
    def
}

fn yaml() -> LanguageDefinition {
    let mut def = language("yaml", "YAML", &["yaml", "yml"]);
    def.line_comments = line_comments(&["#"]);
    def.string_delimiters = delims(&["\"", "'"]);
    def.constants = words("true false null yes no on off");
    def.indent_width = Some(2);
    def.fold = FoldStyle::Indent;
    def
}

fn ini() -> LanguageDefinition {
    let mut def = language("ini", "INI", &["ini", "cfg", "conf", "properties", "env"]);
    def.filenames = filenames(&[".editorconfig", ".gitconfig", ".env", ".npmrc"]);
    def.line_comments = line_comments(&[";", "#"]);
    def.string_delimiters = delims(&["\"", "'"]);
    def.constants = words("true false yes no");
    def.indent_width = Some(2);
    def.fold = FoldStyle::None;
    def
}

fn diff() -> LanguageDefinition {
    let mut def = language("diff", "Diff", &["diff", "patch"]);
    def.indent_width = Some(4);
    def.fold = FoldStyle::None;
    def
}

fn dockerfile() -> LanguageDefinition {
    let mut def = language("dockerfile", "Dockerfile", &["dockerfile"]);
    def.filenames = filenames(&["Dockerfile", "Containerfile"]);
    def.line_comments = line_comments(&["#"]);
    def.string_delimiters = delims(&["\"", "'"]);
    def.case_insensitive = true;
    def.keywords = words(
        "from run cmd label maintainer expose env add copy entrypoint volume user workdir arg \
         onbuild stopsignal healthcheck shell as",
    );
    def.indent_width = Some(4);
    def.fold = FoldStyle::None;
    def
}

fn makefile() -> LanguageDefinition {
    let mut def = language("makefile", "Makefile", &["mk", "mak"]);
    def.filenames = filenames(&["Makefile", "makefile", "GNUmakefile"]);
    def.line_comments = line_comments(&["#"]);
    def.string_delimiters = delims(&["\"", "'"]);
    def.keywords = words(
        "ifeq ifneq ifdef ifndef else endif include define endef export unexport override \
         private vpath sinclude wildcard patsubst subst foreach call eval origin shell error \
         warning info",
    );
    def.constants = words("true false");
    def.indent_width = Some(4);
    def.indent_with_tabs = true;
    def.fold = FoldStyle::Indent;
    def
}
