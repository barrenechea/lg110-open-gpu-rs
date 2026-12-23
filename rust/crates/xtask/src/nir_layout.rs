use std::collections::BTreeMap;
use std::error::Error;
use std::fmt::Write;
use std::fs;
use std::path::Path;
use std::process::Command;

use crate::mesa_flags::{DRIVER_C, driver_command};
use crate::parity::MESA_BUILD;
use crate::{Paths, run_command};

const ANONYMOUS: &str = "__bindgen";
const BINDGEN_ALIGN_FIELD: &str = "_bindgen_align";

const BINDGEN_HELPERS: &[&str] = &["__BindgenBitfieldUnit<", "__IncompleteArrayField<"];

// glibc's stdlib.h defines this one for C only, so C++ gets the pthread_once_t of Mesa's c11/threads.h.
const C_ONLY_ALIAS: &str = "once_flag";

// C++ needs `struct` where a function has the same name, and the scope of a nested struct.
const CPP_NAMES: &[(&str, &str)] = &[
    (
        "nir_function_impl_nir_dom_lca_info",
        "nir_function_impl::nir_dom_lca_info",
    ),
    ("nir_variable_data", "nir_variable::nir_variable_data"),
    ("util_format_description", "struct util_format_description"),
    (
        "util_format_pack_description",
        "struct util_format_pack_description",
    ),
    (
        "util_format_unpack_description",
        "struct util_format_unpack_description",
    ),
];

const PROLOGUE: &str = r"#include <cstddef>
#include <cstdint>
#include <type_traits>
#include <utility>
template <class T> using Pointer = T *;
template <class T> using ConstPointer = const T *;
template <class T, size_t N> using Array = T[N];
template <class T> using OpenArray = T[];
template <class T, bool = std::is_enum_v<T>> struct Plain { using type = std::remove_cv_t<T>; };
template <class T> struct Plain<T, true> { using type = std::underlying_type_t<T>; };
";

struct Facts {
    layouts: Vec<String>,
    fields: Vec<String>,
    aliases: Vec<String>,
    constants: Vec<String>,
}

/// Compiles the layout, types and enum values of the NIR bindings as C++ assertions with the driver's flags.
pub(crate) fn check(
    paths: &Paths,
    header: &Path,
    bindings: &str,
    dir: &Path,
) -> Result<(), Box<dyn Error>> {
    let facts = scan(bindings)?;
    let mut source = format!("#include \"{}\"\n{PROLOGUE}", header.display());
    for (kind, conditions) in facts.kinds() {
        for condition in conditions {
            writeln!(source, "static_assert({condition}, \"{kind}\");")?;
        }
    }
    let file = dir.join("layout.cpp");
    fs::write(&file, source)?;
    let mut flags = driver_command(paths, DRIVER_C)?;
    flags.retain(|flag| !flag.starts_with("-W"));
    let mut command = Command::new(paths.cross_tool(Paths::CROSS_GXX));
    command
        .current_dir(paths.repo.join(MESA_BUILD))
        .args(flags)
        .args(["-std=c++17", "-w", "-fsyntax-only"])
        .arg(&file);
    run_command(command)?;
    let counts = facts
        .kinds()
        .map(|(kind, conditions)| format!("{} {kind}", conditions.len()))
        .join(", ");
    eprintln!("gen-nir: the driver build agrees with the bindings: {counts} facts");
    Ok(())
}

impl Facts {
    fn kinds(&self) -> [(&'static str, &[String]); 4] {
        [
            ("layout", &self.layouts),
            ("field type", &self.fields),
            ("alias", &self.aliases),
            ("constant", &self.constants),
        ]
    }
}

fn cpp_name(name: &str) -> &str {
    CPP_NAMES
        .iter()
        .find_map(|(rust, cpp)| (*rust == name).then_some(*cpp))
        .unwrap_or(name)
}

fn cpp_field(field: &str) -> &str {
    field.strip_suffix('_').unwrap_or(field)
}

fn is_callback(rust: &str) -> bool {
    rust.starts_with("::std::option::Option<")
}

fn cpp_type(rust: &str) -> Result<String, String> {
    let rust = rust.trim();
    if let Some(target) = rust.strip_prefix("*mut ") {
        return Ok(format!("Pointer<{}>", cpp_type(target)?));
    }
    if let Some(target) = rust.strip_prefix("*const ") {
        return Ok(format!("ConstPointer<{}>", cpp_type(target)?));
    }
    if let Some(element) = rust
        .strip_prefix("__IncompleteArrayField<")
        .and_then(|rest| rest.strip_suffix('>'))
    {
        return Ok(format!("OpenArray<{}>", cpp_type(element)?));
    }
    if let Some((element, length)) = rust
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .and_then(|rest| rest.rsplit_once(';'))
    {
        let length = length.trim().trim_end_matches("usize");
        return Ok(format!("Array<{}, {length}>", cpp_type(element)?));
    }
    let name = rust.strip_prefix("::std::os::raw::").unwrap_or(rust);
    let cpp = match name {
        "bool" => "bool",
        "u8" => "uint8_t",
        "u16" => "uint16_t",
        "u32" => "uint32_t",
        "u64" => "uint64_t",
        "usize" => "size_t",
        "i8" => "int8_t",
        "i16" => "int16_t",
        "i32" => "int32_t",
        "i64" => "int64_t",
        "f32" | "c_float" => "float",
        "f64" | "c_double" => "double",
        "c_void" => "void",
        "c_char" => "char",
        "c_schar" => "signed char",
        "c_uchar" => "unsigned char",
        "c_short" => "short",
        "c_ushort" => "unsigned short",
        "c_int" => "int",
        "c_uint" => "unsigned int",
        "c_long" => "long",
        "c_ulong" => "unsigned long",
        "c_longlong" => "long long",
        "c_ulonglong" => "unsigned long long",
        _ if is_identifier(name) => cpp_name(name),
        _ => return Err(format!("unknown type {rust:?}")),
    };
    Ok(cpp.into())
}

fn is_identifier(name: &str) -> bool {
    name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn scan(bindings: &str) -> Result<Facts, String> {
    for item in after_each(bindings, "\npub ") {
        if !["const ", "struct ", "type ", "union "]
            .iter()
            .any(|form| item.starts_with(form))
        {
            return Err(format!("unknown item {:?}", item.lines().next()));
        }
    }
    let members = scan_members(bindings)?;
    let labels = bindings
        .replace("[\n        \"", "[\"")
        .replace("\",\n    ]", "\"]");
    let (mut layouts, offsets) = scan_layouts(&labels)?;
    let mut fields = Vec::new();
    for name in members.keys().filter(|name| !name.contains(ANONYMOUS)) {
        for member in flatten(&members, &offsets, name, "", Some(0))? {
            let owner = cpp_name(name);
            if let Some(offset) = member.nested_offset {
                layouts.push(format!("offsetof({owner}, {}) == {offset}", member.path));
            }
            if let Some(cpp) = member.cpp {
                fields.push(format!(
                    "std::is_same_v<std::remove_cv_t<std::remove_reference_t<decltype((std::declval<{owner}&>().{}))>>, {cpp}>",
                    member.path
                ));
            }
        }
    }
    for (name, _) in members.iter().filter(|(_, fields)| !fields.is_empty()) {
        for fact in ["Size", "Alignment"] {
            if !labels.contains(&format!("[\"{fact} of {name}\"]")) {
                return Err(format!("no {fact} of {name}"));
            }
        }
    }
    let facts = Facts {
        layouts,
        fields,
        aliases: scan_aliases(bindings)?,
        constants: scan_constants(bindings)?,
    };
    for (kind, conditions) in facts.kinds() {
        if conditions.is_empty() {
            return Err(format!("no {kind} facts in the NIR bindings"));
        }
    }
    Ok(facts)
}

struct Member {
    path: String,
    // bindgen emits no offset for a member without a name.
    nested_offset: Option<usize>,
    cpp: Option<String>,
}

type Members<'a> = BTreeMap<&'a str, Vec<(&'a str, &'a str)>>;
type Offsets<'a> = BTreeMap<(&'a str, &'a str), usize>;

/// Lists the fields of a type, with those of its unnamed structs and unions under their C path.
fn flatten(
    members: &Members,
    offsets: &Offsets,
    name: &str,
    prefix: &str,
    base: Option<usize>,
) -> Result<Vec<Member>, String> {
    let mut flat = Vec::new();
    for (field, rust) in members
        .get(name)
        .ok_or_else(|| format!("no body for {name}"))?
    {
        let is_unnamed = field.starts_with(ANONYMOUS);
        if *field == BINDGEN_ALIGN_FIELD
            || rust.starts_with("__BindgenBitfieldUnit<")
            || (is_unnamed && !rust.contains(ANONYMOUS))
        {
            continue;
        }
        let offset = if is_unnamed {
            None
        } else {
            let offset = offsets
                .get(&(name, field))
                .ok_or_else(|| format!("no offset for {name}::{field}"))?;
            base.map(|base| base + offset)
        };
        let path = format!("{prefix}{}", cpp_field(field));
        if rust.contains(ANONYMOUS) && !is_callback(rust) {
            let (inner, index) = match rust.strip_prefix('[').and_then(|r| r.split_once(';')) {
                Some((element, _)) => (element, "[0]"),
                None => (*rust, ""),
            };
            let prefix = if is_unnamed {
                prefix.to_string()
            } else {
                format!("{path}{index}.")
            };
            flat.extend(flatten(members, offsets, inner, &prefix, offset)?);
        } else {
            let cpp = if is_callback(rust) {
                None
            } else {
                Some(cpp_type(rust)?)
            };
            flat.push(Member {
                path,
                nested_offset: offset.filter(|_| name.contains(ANONYMOUS)),
                cpp,
            });
        }
    }
    Ok(flat)
}

fn after_each<'a>(text: &'a str, marker: &'a str) -> impl Iterator<Item = &'a str> {
    text.match_indices(marker)
        .map(|(start, _)| &text[start + marker.len()..])
}

fn scan_layouts(bindings: &str) -> Result<(Vec<String>, Offsets<'_>), String> {
    let mut layouts = Vec::new();
    let mut offsets = Offsets::new();
    for tail in after_each(bindings, "[\"") {
        let (label, rest) = tail.split_once("\"]").ok_or("unterminated layout label")?;
        let value = rest
            .split_once("usize]")
            .and_then(|(expression, _)| expression.rsplit_once("- "))
            .and_then(|(_, value)| value.parse::<usize>().ok())
            .ok_or_else(|| format!("no value for {label:?}"))?;
        let left = if let Some(name) = label.strip_prefix("Size of ") {
            format!("sizeof({})", cpp_name(name))
        } else if let Some(name) = label.strip_prefix("Alignment of ") {
            format!("alignof({})", cpp_name(name))
        } else if let Some((name, field)) = label
            .strip_prefix("Offset of field: ")
            .and_then(|member| member.split_once("::"))
        {
            offsets.insert((name, field), value);
            format!("offsetof({}, {})", cpp_name(name), cpp_field(field))
        } else {
            return Err(format!("unknown layout label {label:?}"));
        };
        if !label.contains(ANONYMOUS) {
            layouts.push(format!("{left} == {value}"));
        }
    }
    Ok((layouts, offsets))
}

fn scan_members(bindings: &str) -> Result<Members<'_>, String> {
    let mut members = Members::new();
    for keyword in ["\npub struct ", "\npub union "] {
        for item in after_each(bindings, keyword) {
            if BINDGEN_HELPERS
                .iter()
                .any(|helper| item.starts_with(helper))
            {
                continue;
            }
            let (name, tail) = item
                .split_once(" {\n")
                .filter(|(name, _)| is_identifier(name))
                .ok_or_else(|| format!("unknown type form {:?}", item.lines().next()))?;
            let end = tail
                .find("\n}")
                .ok_or_else(|| format!("unterminated type {name}"))?;
            let start = item.len() - tail.len() - 1;
            let body = &item[start..start + end + 2];
            for line in after_each(body, "\n    ") {
                if !["pub ", "#[", "_unused: ", " ", ">,"]
                    .iter()
                    .any(|form| line.starts_with(form))
                {
                    return Err(format!(
                        "unknown member {:?} in {name}",
                        line.lines().next()
                    ));
                }
            }
            let mut fields = Vec::new();
            for member in after_each(body, "\n    pub ") {
                let (field, rust) = member
                    .split_once(':')
                    .ok_or_else(|| format!("unknown member in {name}"))?;
                let (rust, _) = rust
                    .split_once(",\n")
                    .ok_or_else(|| format!("no type for {name}::{field}"))?;
                fields.push((field, rust.trim()));
            }
            members.insert(name, fields);
        }
    }
    Ok(members)
}

fn scan_aliases(bindings: &str) -> Result<Vec<String>, String> {
    let mut aliases = Vec::new();
    for item in after_each(bindings, "\npub type ") {
        let (name, rust) = item
            .split_once(";\n")
            .and_then(|(declaration, _)| declaration.split_once('='))
            .ok_or("alias without a target")?;
        let (name, rust) = (name.trim(), rust.trim());
        if name == C_ONLY_ALIAS || is_callback(rust) {
            continue;
        }
        aliases.push(format!(
            "std::is_same_v<Plain<{name}>::type, Plain<{}>::type>",
            cpp_type(rust)?
        ));
    }
    Ok(aliases)
}

fn scan_constants(bindings: &str) -> Result<Vec<String>, String> {
    let mut constants = Vec::new();
    for item in after_each(bindings, "\npub const ") {
        let ((name, rust), value) = item
            .split_once(";\n")
            .and_then(|(declaration, _)| declaration.split_once('='))
            .and_then(|(left, value)| Some((left.split_once(':')?, value.trim())))
            .ok_or("constant without a value")?;
        let rust = rust.trim();
        let constant = name
            .strip_prefix(rust)
            .and_then(|rest| rest.strip_prefix('_'))
            .ok_or_else(|| format!("{name} does not start with {rust}"))?;
        constants.push(format!("(long long)({constant}) == {value}LL"));
    }
    Ok(constants)
}

#[cfg(test)]
mod tests {
    use super::{cpp_type, scan};

    const BINDINGS: &str = r#"
pub const color_RED: color = 1;
pub const outer__bindgen_ty_1_A: outer__bindgen_ty_1 = 0;
pub type color = ::std::os::raw::c_uchar;
pub type a_name_that_rustfmt_wraps =
    ::std::os::raw::c_int;
pub type callback = ::std::option::Option<unsafe extern "C" fn()>;
#[repr(C)]
pub struct node {
    pub next: *mut node,
    #[doc = " kind"]
    pub type_: color,
    pub __bindgen_anon_1: node__bindgen_ty_1,
    pub visit: ::std::option::Option<
        unsafe extern "C" fn(
            node: *mut node,
        ),
    >,
    pub arr: [node__bindgen_ty_2; 2usize],
    pub _bitfield_1: __BindgenBitfieldUnit<[u8; 1usize]>,
    pub __bindgen_padding_0: u8,
}
pub union node__bindgen_ty_1 {
    pub parent: *mut node,
    pub count: u32,
}
pub struct node__bindgen_ty_2 {
    pub pad: u32,
    pub index: u32,
}
const _: () = {
    ["Size of nir_variable_data"][::std::mem::size_of::<nir_variable_data>() - 64usize];
    ["Size of node"][::std::mem::size_of::<node>() - 64usize];
    ["Alignment of node"][::std::mem::align_of::<node>() - 8usize];
    ["Size of node__bindgen_ty_1"][::std::mem::size_of::<node__bindgen_ty_1>() - 8usize];
    ["Alignment of node__bindgen_ty_1"][::std::mem::align_of::<node__bindgen_ty_1>() - 8usize];
    ["Size of node__bindgen_ty_2"][::std::mem::size_of::<node__bindgen_ty_2>() - 8usize];
    ["Alignment of node__bindgen_ty_2"][::std::mem::align_of::<node__bindgen_ty_2>() - 4usize];
    ["Offset of field: node::next"][::std::mem::offset_of!(node, next) - 0usize];
    ["Offset of field: node::type_"]
        [::std::mem::offset_of!(node, type_) - 8usize];
    [
        "Offset of field: node::visit",
    ][::std::mem::offset_of!(node, visit) - 32usize];
    ["Offset of field: node::arr"][::std::mem::offset_of!(node, arr) - 40usize];
    ["Offset of field: node__bindgen_ty_1::parent"][::std::mem::offset_of!(node__bindgen_ty_1, parent) - 0usize];
    ["Offset of field: node__bindgen_ty_1::count"][::std::mem::offset_of!(node__bindgen_ty_1, count) - 0usize];
    ["Offset of field: node__bindgen_ty_2::pad"][::std::mem::offset_of!(node__bindgen_ty_2, pad) - 0usize];
    ["Offset of field: node__bindgen_ty_2::index"][::std::mem::offset_of!(node__bindgen_ty_2, index) - 4usize];
};
"#;

    fn field_type(path: &str, cpp: &str) -> String {
        format!(
            "std::is_same_v<std::remove_cv_t<std::remove_reference_t<decltype((std::declval<node&>().{path}))>>, {cpp}>"
        )
    }

    #[test]
    fn scan_reads_each_kind_of_fact_and_follows_unnamed_types() {
        let facts = scan(BINDINGS).unwrap();
        assert_eq!(
            facts.layouts,
            [
                "sizeof(nir_variable::nir_variable_data) == 64",
                "sizeof(node) == 64",
                "alignof(node) == 8",
                "offsetof(node, next) == 0",
                "offsetof(node, type) == 8",
                "offsetof(node, visit) == 32",
                "offsetof(node, arr) == 40",
                "offsetof(node, arr[0].pad) == 40",
                "offsetof(node, arr[0].index) == 44",
            ]
        );
        assert_eq!(
            facts.fields,
            [
                field_type("next", "Pointer<node>"),
                field_type("type", "color"),
                field_type("parent", "Pointer<node>"),
                field_type("count", "uint32_t"),
                field_type("arr[0].pad", "uint32_t"),
                field_type("arr[0].index", "uint32_t"),
            ]
        );
        assert_eq!(
            facts.aliases,
            [
                "std::is_same_v<Plain<color>::type, Plain<unsigned char>::type>",
                "std::is_same_v<Plain<a_name_that_rustfmt_wraps>::type, Plain<int>::type>",
            ]
        );
        assert_eq!(
            facts.constants,
            ["(long long)(RED) == 1LL", "(long long)(A) == 0LL"]
        );
    }

    #[test]
    fn scan_rejects_an_unreadable_item_beside_good_ones() {
        for (item, message) in [
            ("pub enum hue {\n    RED = 1,\n}\n", "unknown item"),
            ("pub struct pair(pub u8);\n", "unknown type form"),
            (
                "pub struct generic<T> {\n    pub a: T,\n}\n",
                "unknown type form",
            ),
            ("pub struct hidden {\n    a: u8,\n}\n", "unknown member"),
            (
                "pub struct last {\n    pub a: u8,\n}\n",
                "no offset for last::a",
            ),
            (
                "pub struct bare {\n    pub a: u8,\n}\n[\"Offset of field: bare::a\"][0 - 0usize];\n",
                "no Size of bare",
            ),
            (
                "pub struct bare {\n    pub a: u8,\n}\n[\"Offset of field: bare::a\"][0 - 0usize];\n[\"Size of bare\"][1 - 1usize];\n",
                "no Alignment of bare",
            ),
            (
                "pub struct odd {\n    pub a: &node,\n}\n[\"Offset of field: odd::a\"][0 - 0usize];\n",
                "unknown type",
            ),
            (
                "pub struct lost {\n    pub a: b__bindgen_ty_1,\n}\n[\"Offset of field: lost::a\"][0 - 0usize];\n",
                "no body for b__bindgen_ty_1",
            ),
            ("pub type borrowed = &node;\n", "unknown type"),
            (
                "pub const RED: color = 1;\n",
                "RED does not start with color",
            ),
            (
                "pub const NAME: &[u8; 2] = b\"a\\0\";\n",
                "NAME does not start with",
            ),
            (
                "[\"Stride of node\"][1 - 8usize];\n",
                "unknown layout label",
            ),
        ] {
            let error = scan(&format!("{BINDINGS}{item}")).err().unwrap();
            assert!(error.starts_with(message), "{item}: {error}");
        }
    }

    #[test]
    fn scan_rejects_an_empty_class() {
        let without_types = |text: &str| {
            text.replace("\npub struct ", "\n")
                .replace("\npub union ", "\n")
        };
        for (bindings, class) in [
            (without_types(BINDINGS).replace('"', ""), "layout"),
            (without_types(BINDINGS), "field type"),
            (BINDINGS.replace("\npub type ", "\n"), "alias"),
            (BINDINGS.replace("\npub const ", "\n"), "constant"),
        ] {
            assert_eq!(
                scan(&bindings).err(),
                Some(format!("no {class} facts in the NIR bindings"))
            );
        }
    }

    #[test]
    fn cpp_type_nests() {
        assert_eq!(
            cpp_type("[*const *mut ::std::os::raw::c_char; 4usize]").unwrap(),
            "Array<ConstPointer<Pointer<char>>, 4>"
        );
        assert_eq!(
            cpp_type("__IncompleteArrayField<nir_src>").unwrap(),
            "OpenArray<nir_src>"
        );
    }
}
