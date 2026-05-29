use std::borrow::Cow;
use std::collections::HashMap;

use ruff_python_trivia::leading_indentation;
use ruff_source_file::UniversalNewlines;

use super::markdown;

/// Extracts parameter documentation from reST field lists in a docstring.
pub(super) struct Parser<'a> {
    docstring: &'a str,
}

impl<'a> Parser<'a> {
    pub(super) const fn new(docstring: &'a str) -> Self {
        Self { docstring }
    }

    pub(super) fn parameter_documentation(&self) -> Vec<ParameterDocumentation> {
        let mut parameters = Vec::new();

        for field_list in FieldList::parse_all(self.docstring) {
            for field in field_list.fields {
                if let Field::Parameter(parameter) = field
                    && !parameter.description.is_empty()
                {
                    parameters.push(ParameterDocumentation {
                        name: parameter.name,
                        description: parameter.description,
                    });
                }
            }
        }

        parameters
    }
}

/// Renders supported top-level reST field lists as Markdown sections.
pub(super) struct Formatter<'a> {
    docstring: &'a str,
}

impl<'a> Formatter<'a> {
    pub(super) const fn new(docstring: &'a str) -> Self {
        Self { docstring }
    }

    /// Returns the original docstring when no supported field list is rendered.
    pub(super) fn render_field_lists(&self) -> Cow<'a, str> {
        let docstring = self.docstring;
        let lines = docstring.lines().collect::<Vec<_>>();
        let mut rendered: Option<Vec<String>> = None;
        let mut markdown_fence: Option<String> = None;
        let mut in_doctest = false;
        let mut index = 0;

        while index < lines.len() {
            let line = lines[index];
            // Field-like text inside fenced blocks and doctests stays literal.
            if let Some(fence) = &markdown_fence {
                if let Some(rendered) = &mut rendered {
                    rendered.push(line.to_string());
                }
                if markdown::closes_fence(line, fence) {
                    markdown_fence = None;
                }
                index += 1;
            } else if in_doctest {
                if let Some(rendered) = &mut rendered {
                    rendered.push(line.to_string());
                }
                if line.trim_start_matches(' ').is_empty() {
                    in_doctest = false;
                }
                index += 1;
            } else if line.trim_start_matches(' ').starts_with(">>>") {
                if let Some(rendered) = &mut rendered {
                    rendered.push(line.to_string());
                }
                in_doctest = true;
                index += 1;
            } else if let Some(fence) = markdown::fence_start(line) {
                if let Some(rendered) = &mut rendered {
                    rendered.push(line.to_string());
                }
                markdown_fence = Some(fence.to_string());
                index += 1;
            } else if FieldStart::indentation(line) == 0 && FieldStart::parse(line).is_some() {
                let (field_list, next_index) = FieldList::parse(&lines, index);
                if let Some(field_list_markdown) = Self::render_field_list(&field_list) {
                    // Keep the borrowed docstring until a field list actually changes.
                    let rendered = rendered.get_or_insert_with(|| {
                        let mut rendered = Vec::with_capacity(lines.len());
                        rendered.extend(lines[..index].iter().map(|line| (*line).to_string()));
                        rendered
                    });
                    rendered.push(field_list_markdown);
                } else if let Some(rendered) = &mut rendered {
                    rendered.extend(
                        lines[index..next_index]
                            .iter()
                            .map(|line| (*line).to_string()),
                    );
                }
                index = next_index;
            } else {
                if let Some(rendered) = &mut rendered {
                    rendered.push(line.to_string());
                }
                index += 1;
            }
        }

        if let Some(rendered) = rendered {
            Cow::Owned(rendered.join("\n"))
        } else {
            Cow::Borrowed(docstring)
        }
    }

    fn render_field_list(field_list: &FieldList) -> Option<String> {
        let parameters = field_list
            .fields
            .iter()
            .filter_map(|field| match field {
                Field::Parameter(parameter) => Some(parameter),
                _ => None,
            })
            .collect::<Vec<_>>();

        let returns = field_list
            .fields
            .iter()
            .filter_map(|field| match field {
                Field::Returns(returns) => Some(returns),
                _ => None,
            })
            .collect::<Vec<_>>();

        let return_type = field_list.fields.iter().find_map(|field| match field {
            Field::ReturnType(return_type) => Some(return_type.ty.as_str()),
            _ => None,
        });

        let raises = field_list
            .fields
            .iter()
            .filter_map(|field| match field {
                Field::Raises(raises) => Some(raises),
                _ => None,
            })
            .collect::<Vec<_>>();

        let has_rendered_fields = !parameters.is_empty()
            || !returns.is_empty()
            || return_type.is_some()
            || !raises.is_empty();

        if !has_rendered_fields {
            return None;
        }

        let mut output = String::new();
        if !parameters.is_empty() {
            output.push_str("## Parameters\n");
            let parameter_types = Self::parameter_types(field_list);
            for parameter in parameters {
                let ty = parameter
                    .ty
                    .as_deref()
                    .or_else(|| parameter_types.get(parameter.name.as_str()).copied());
                output.push_str(&Self::render_field_entry(
                    Some(parameter.name.as_str()),
                    ty,
                    parameter.description.as_str(),
                ));
                output.push('\n');
            }
            output.pop();
        }

        if !returns.is_empty() || return_type.is_some() {
            if !output.is_empty() {
                output.push_str("\n\n");
            }
            output.push_str("## Returns\n");
            if returns.is_empty() {
                output.push_str(&Self::render_field_entry(None, return_type, ""));
            } else {
                for returns in returns {
                    output.push_str(&Self::render_field_entry(
                        returns.name.as_deref(),
                        return_type,
                        returns.description.as_str(),
                    ));
                    output.push('\n');
                }
                output.pop();
            }
        }

        if !raises.is_empty() {
            if !output.is_empty() {
                output.push_str("\n\n");
            }
            output.push_str("## Raises\n");
            for raises in raises {
                output.push_str(&Self::render_field_entry(
                    raises.exception.as_deref(),
                    None,
                    raises.description.as_str(),
                ));
                output.push('\n');
            }
            output.pop();
        }

        let raw_fields = Self::raw_fields_to_preserve(field_list);
        if !raw_fields.is_empty() {
            if !output.is_empty() {
                output.push_str("\n\n");
            }
            output.push_str(&raw_fields.join("\n"));
        }

        Some(output)
    }

    fn parameter_types(field_list: &FieldList) -> HashMap<&str, &str> {
        let mut parameter_types = HashMap::new();
        for field in &field_list.fields {
            if let Field::ParameterType(parameter_type) = field
                && !parameter_type.ty.is_empty()
            {
                parameter_types
                    .entry(parameter_type.name.as_str())
                    .or_insert(parameter_type.ty.as_str());
            }
        }
        parameter_types
    }

    fn raw_fields_to_preserve(field_list: &FieldList) -> Vec<String> {
        let parameter_names = field_list
            .fields
            .iter()
            .filter_map(|field| match field {
                Field::Parameter(parameter) => Some(parameter.name.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();

        field_list
            .fields
            .iter()
            .filter_map(|field| match field {
                Field::ParameterType(parameter_type)
                    if !parameter_names.contains(&parameter_type.name.as_str()) =>
                {
                    Some(parameter_type.raw.clone())
                }
                Field::Unsupported(unsupported) => Some(unsupported.raw.clone()),
                _ => None,
            })
            .collect()
    }

    fn render_field_entry(name: Option<&str>, ty: Option<&str>, description: &str) -> String {
        let mut entry = String::new();
        if let Some(name) = name {
            entry.push_str(&Self::markdown_code_span(name));
        }

        if let Some(ty) = ty
            && !ty.is_empty()
        {
            if !entry.is_empty() {
                entry.push(' ');
            }
            entry.push('(');
            entry.push_str(&Self::markdown_code_span(ty));
            entry.push(')');
        }

        if !description.is_empty() {
            let starts_with_markdown_block =
                Self::description_starts_with_markdown_block(description);
            if !entry.is_empty() {
                if starts_with_markdown_block {
                    entry.push_str(":\n");
                } else {
                    entry.push_str(": ");
                }
            }
            if starts_with_markdown_block {
                entry.push_str(description);
            } else {
                entry.push_str(&description.replace('\n', "\n    "));
            }
        }

        entry
    }

    fn description_starts_with_markdown_block(description: &str) -> bool {
        let Some(first_line) = description.lines().next() else {
            return false;
        };
        let first_line = first_line.trim_start_matches(' ');

        markdown::fence_start(first_line).is_some() || first_line.starts_with(">>>")
    }

    fn markdown_code_span(text: &str) -> String {
        let mut longest_backtick_run = 0;
        let mut current_backtick_run = 0;

        for char in text.chars() {
            if char == '`' {
                current_backtick_run += 1;
                longest_backtick_run = longest_backtick_run.max(current_backtick_run);
            } else {
                current_backtick_run = 0;
            }
        }

        let delimiter = "`".repeat(longest_backtick_run + 1);
        if text.starts_with('`') || text.ends_with('`') {
            format!("{delimiter} {text} {delimiter}")
        } else {
            format!("{delimiter}{text}{delimiter}")
        }
    }
}

/// Parameter documentation extracted from a reST field list.
pub(super) struct ParameterDocumentation {
    pub(super) name: String,
    pub(super) description: String,
}

/// A contiguous block of adjacent reST field entries.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FieldList {
    fields: Vec<Field>,
}

impl FieldList {
    fn parse_all(docstring: &str) -> Vec<Self> {
        let lines: Vec<&str> = docstring
            .universal_newlines()
            .map(|line| line.as_str())
            .collect();
        let mut field_lists = Vec::new();
        let mut index = 0;

        while index < lines.len() {
            if FieldStart::parse(lines[index]).is_some() {
                let (field_list, next_index) = Self::parse(&lines, index);
                if !field_list.fields.is_empty() {
                    field_lists.push(field_list);
                }
                index = next_index;
            } else {
                index += 1;
            }
        }

        field_lists
    }

    fn parse(lines: &[&str], start: usize) -> (Self, usize) {
        debug_assert!(start < lines.len());
        debug_assert!(FieldStart::parse(lines[start]).is_some());

        let field_list_indent = FieldStart::indentation(lines[start]);
        let mut fields = Vec::new();
        let mut current: Option<FieldBuilder> = None;
        let mut index = start;

        while let Some(line) = lines.get(index) {
            if let Some(field) = Self::field_start_at_indent(line, field_list_indent) {
                if let Some(field) = current.take().map(FieldBuilder::finish) {
                    fields.push(field);
                }
                current = Some(FieldBuilder::new(field));
                index += 1;
                continue;
            }

            let Some(field) = &mut current else {
                break;
            };

            let trimmed = line.trim();
            if trimmed.is_empty() {
                // Blank lines belong to the field only when another field or
                // an indented continuation follows.
                let mut next_non_blank = index + 1;
                while let Some(next_line) = lines.get(next_non_blank)
                    && next_line.trim().is_empty()
                {
                    next_non_blank += 1;
                }

                if let Some(next_line) = lines.get(next_non_blank)
                    && (Self::field_start_at_indent(next_line, field.indent).is_some()
                        || FieldStart::indentation(next_line) > field.indent)
                {
                    field.lines.push(String::new());
                    field.raw_lines.push((*line).to_string());
                    index += 1;
                    continue;
                }

                break;
            }

            if FieldStart::indentation(line) > field.indent {
                field.lines.push(trimmed.to_string());
                field.raw_lines.push((*line).to_string());
                index += 1;
            } else {
                break;
            }
        }

        if let Some(field) = current.map(FieldBuilder::finish) {
            fields.push(field);
        }

        debug_assert!(index > start);
        debug_assert!(fields.iter().all(Field::has_valid_invariants));

        (Self { fields }, index)
    }

    fn field_start_at_indent(line: &str, indent: usize) -> Option<FieldStart> {
        if FieldStart::indentation(line) == indent {
            FieldStart::parse(line)
        } else {
            None
        }
    }
}

/// A parsed field with its body collected.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Field {
    /// `:param name:` with an optional inline type.
    Parameter(ParameterField),
    /// `:type name:`.
    ParameterType(ParameterTypeField),
    /// `:return:` or `:returns:`, optionally named.
    Returns(ReturnsField),
    /// `:rtype:`.
    ReturnType(ReturnTypeField),
    /// `:raises exception:`.
    Raises(RaisesField),
    /// A field that is preserved verbatim.
    Unsupported(UnsupportedField),
}

impl Field {
    fn has_valid_invariants(&self) -> bool {
        match self {
            Self::Parameter(parameter) => {
                !parameter.name.is_empty() && parameter.ty.as_ref().is_none_or(|ty| !ty.is_empty())
            }
            Self::ParameterType(parameter_type) => {
                !parameter_type.name.is_empty() && !parameter_type.raw.is_empty()
            }
            Self::Returns(returns) => returns.name.as_ref().is_none_or(|name| !name.is_empty()),
            Self::ReturnType(_) => true,
            Self::Raises(raises) => raises
                .exception
                .as_ref()
                .is_none_or(|exception| !exception.is_empty()),
            Self::Unsupported(unsupported) => !unsupported.raw.is_empty(),
        }
    }
}

/// A parameter field body and optional inline type.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ParameterField {
    name: String,
    ty: Option<String>,
    description: String,
}

/// A parameter type field, including raw text for preservation.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ParameterTypeField {
    name: String,
    ty: String,
    raw: String,
}

/// A return field body and optional name.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ReturnsField {
    name: Option<String>,
    description: String,
}

/// A return type field body.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ReturnTypeField {
    ty: String,
}

/// A raises field body and optional exception.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RaisesField {
    exception: Option<String>,
    description: String,
}

/// A field kept in its original source form.
#[derive(Debug, Clone, PartialEq, Eq)]
struct UnsupportedField {
    raw: String,
}

/// The opening line of a field entry.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FieldStart {
    indent: usize,
    kind: FieldKind,
    body: String,
    raw: String,
}

impl FieldStart {
    fn parse(line: &str) -> Option<Self> {
        let trimmed = line.trim_start();
        let after_opening_colon = trimmed.strip_prefix(':')?;
        let (name_and_argument, body) = after_opening_colon.split_once(':')?;
        let name_and_argument = name_and_argument.trim();
        if name_and_argument.is_empty() {
            return None;
        }

        let name_end = name_and_argument
            .find(char::is_whitespace)
            .unwrap_or(name_and_argument.len());
        debug_assert!(name_and_argument.is_char_boundary(name_end));

        let name = &name_and_argument[..name_end];
        let argument = name_and_argument[name_end..].trim();
        let kind = FieldKind::parse(name, argument);
        let indent = Self::indentation(line);

        debug_assert!(line.is_char_boundary(indent));

        Some(Self {
            indent,
            kind,
            body: body.trim_start().to_string(),
            raw: line.to_string(),
        })
    }

    fn indentation(line: &str) -> usize {
        leading_indentation(line).len()
    }
}

/// A recognized field name and argument before the body is collected.
#[derive(Debug, Clone, PartialEq, Eq)]
enum FieldKind {
    Parameter { name: String, ty: Option<String> },
    ParameterType { name: String },
    Returns { name: Option<String> },
    ReturnType,
    Raises { exception: Option<String> },
    Unsupported,
}

impl FieldKind {
    fn parse(name: &str, argument: &str) -> Self {
        match name {
            "param" | "parameter" | "arg" | "argument" | "key" | "keyword" | "kwarg"
            | "kwparam" => Self::parse_parameter_argument(argument)
                .map(|(ty, name)| Self::Parameter { name, ty })
                .unwrap_or(Self::Unsupported),
            "type" | "paramtype" => Self::parse_parameter_name(argument)
                .map(|name| Self::ParameterType { name })
                .unwrap_or(Self::Unsupported),
            "return" | "returns" => Self::Returns {
                name: Self::parse_parameter_name(argument),
            },
            "rtype" => Self::ReturnType,
            "raises" | "raise" | "except" | "exception" => {
                let exception = argument.trim();
                Self::Raises {
                    exception: (!exception.is_empty()).then(|| exception.to_string()),
                }
            }
            _ => Self::Unsupported,
        }
    }

    fn parse_parameter_argument(argument: &str) -> Option<(Option<String>, String)> {
        let argument = argument.trim();
        if argument.is_empty() {
            return None;
        }

        let name_start = argument
            .char_indices()
            .rev()
            .find_map(|(index, char)| char.is_whitespace().then_some(index + char.len_utf8()));

        // The final whitespace-delimited token is the parameter name.
        if let Some(name_start) = name_start {
            let ty = argument[..name_start].trim();
            let name = argument[name_start..].trim();
            let name = Self::parse_parameter_name(name)?;

            Some(((!ty.is_empty()).then(|| ty.to_string()), name))
        } else {
            Some((None, Self::parse_parameter_name(argument)?))
        }
    }

    fn parse_parameter_name(name: &str) -> Option<String> {
        let name = Self::normalize_parameter_name(name);
        if name.is_empty() { None } else { Some(name) }
    }

    fn normalize_parameter_name(name: &str) -> String {
        name.trim().trim_start_matches('*').to_string()
    }
}

/// Accumulates one field's normalized body and raw source.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FieldBuilder {
    indent: usize,
    kind: FieldKind,
    lines: Vec<String>,
    raw_lines: Vec<String>,
}

impl FieldBuilder {
    fn new(start: FieldStart) -> Self {
        Self {
            indent: start.indent,
            kind: start.kind,
            lines: vec![start.body],
            raw_lines: vec![start.raw],
        }
    }

    fn finish(self) -> Field {
        debug_assert!(!self.lines.is_empty());
        debug_assert!(!self.raw_lines.is_empty());
        debug_assert_eq!(self.lines.len(), self.raw_lines.len());

        let body = self.lines.join("\n").trim().to_string();
        let raw = self.raw_lines.join("\n");

        let field = match self.kind {
            FieldKind::Parameter { name, ty } => Field::Parameter(ParameterField {
                name,
                ty,
                description: body,
            }),
            FieldKind::ParameterType { name } => Field::ParameterType(ParameterTypeField {
                name,
                ty: body,
                raw,
            }),
            FieldKind::Returns { name } => Field::Returns(ReturnsField {
                name,
                description: body,
            }),
            FieldKind::ReturnType => Field::ReturnType(ReturnTypeField { ty: body }),
            FieldKind::Raises { exception } => Field::Raises(RaisesField {
                exception,
                description: body,
            }),
            FieldKind::Unsupported => Field::Unsupported(UnsupportedField { raw }),
        };

        debug_assert!(field.has_valid_invariants());
        field
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use insta::assert_snapshot;

    use super::{Formatter, Parser};

    #[test]
    fn parameter_documentation_extracts_parameters() {
        let docstring = r#"
        This is a function description.

        :param str param1: The first parameter description
        :param int param2: The second parameter description
            This is a continuation of param2 description.
        :param param3: A parameter without type annotation
        :returns: The return value description
        :rtype: str
        "#;
        let param_docs = parameter_documentation(docstring);

        assert_eq!(param_docs.len(), 3);
        assert_eq!(
            param_docs.get("param1").expect("param1 should exist"),
            "The first parameter description"
        );
        assert_eq!(
            param_docs.get("param2").expect("param2 should exist"),
            "The second parameter description\nThis is a continuation of param2 description."
        );
        assert_eq!(
            param_docs.get("param3").expect("param3 should exist"),
            "A parameter without type annotation"
        );
    }

    #[test]
    fn parameter_documentation_stops_at_field_boundaries() {
        let docstring = r#"
        :param param: The parameter description
        :type param: bool
        :returns value: The return value description
        :rtype: str
        "#;
        let param_docs = parameter_documentation(docstring);

        assert_eq!(param_docs.len(), 1);
        assert_eq!(
            param_docs.get("param").expect("param should exist"),
            "The parameter description"
        );
    }

    #[test]
    fn parameter_documentation_supports_complex_arguments() {
        let docstring = r#"
        :param list[str] names: The names to process.
        :param **kwargs: Extra keyword arguments.
        "#;
        let param_docs = parameter_documentation(docstring);

        assert_eq!(param_docs.len(), 2);
        assert_eq!(
            param_docs.get("names").expect("names should exist"),
            "The names to process."
        );
        assert_eq!(
            param_docs.get("kwargs").expect("kwargs should exist"),
            "Extra keyword arguments."
        );
    }

    #[test]
    fn parameter_documentation_supports_parameter_aliases() {
        let docstring = r#"
        :parameter first: The first parameter.
        :arg second: The second parameter.
        :argument third: The third parameter.
        :key fourth: The fourth parameter.
        :keyword fifth: The fifth parameter.
        :kwarg sixth: The sixth parameter.
        :kwparam seventh: The seventh parameter.
        "#;
        let param_docs = parameter_documentation(docstring);

        assert_eq!(param_docs.len(), 7);
        assert_eq!(
            param_docs.get("first").expect("first should exist"),
            "The first parameter."
        );
        assert_eq!(
            param_docs.get("second").expect("second should exist"),
            "The second parameter."
        );
        assert_eq!(
            param_docs.get("third").expect("third should exist"),
            "The third parameter."
        );
        assert_eq!(
            param_docs.get("fourth").expect("fourth should exist"),
            "The fourth parameter."
        );
        assert_eq!(
            param_docs.get("fifth").expect("fifth should exist"),
            "The fifth parameter."
        );
        assert_eq!(
            param_docs.get("sixth").expect("sixth should exist"),
            "The sixth parameter."
        );
        assert_eq!(
            param_docs.get("seventh").expect("seventh should exist"),
            "The seventh parameter."
        );
    }

    #[test]
    fn parameter_documentation_ignores_parameters_without_names_after_normalization() {
        let docstring = ":param **: Missing a parameter name.";

        assert!(parameter_documentation(docstring).is_empty());
    }

    #[test]
    fn field_lists_render_as_markdown_sections() {
        let docstring = "\
This is a function description.

:param str param1: The first parameter description
:param param2: The second parameter description
:type param2: int
:returns baz: The return value description
:rtype: str";

        assert_snapshot!(Formatter::new(docstring).render_field_lists(), @"
        This is a function description.

        ## Parameters
        `param1` (`str`): The first parameter description
        `param2` (`int`): The second parameter description

        ## Returns
        `baz` (`str`): The return value description
        ");
    }

    #[test]
    fn field_lists_keep_indented_field_syntax_in_field_body() {
        let docstring = "\
:param foo:
    :class:`Bar` instance
:param baz: Another parameter";

        assert_snapshot!(Formatter::new(docstring).render_field_lists(), @"
        ## Parameters
        `foo`: :class:`Bar` instance
        `baz`: Another parameter
        ");

        let param_docs = parameter_documentation(docstring);
        assert_eq!(param_docs.len(), 2);
        assert_eq!(
            param_docs.get("foo").expect("foo should exist"),
            ":class:`Bar` instance"
        );
        assert_eq!(
            param_docs.get("baz").expect("baz should exist"),
            "Another parameter"
        );
    }

    #[test]
    fn field_lists_render_types_with_rest_inline_markup_as_code_spans() {
        let docstring = "\
:param foo: The object.
:type foo: :class:`Bar`
:returns: The new object.
:rtype: :class:`Bar`";

        assert_snapshot!(Formatter::new(docstring).render_field_lists(), @"
        ## Parameters
        `foo` (`` :class:`Bar` ``): The object.

        ## Returns
        (`` :class:`Bar` ``): The new object.
        ");
    }

    #[test]
    fn field_lists_render_parameter_aliases_as_markdown() {
        let docstring = "\
:parameter first: The first parameter.
:arg second: The second parameter.
:argument third: The third parameter.
:key fourth: The fourth parameter.
:keyword fifth: The fifth parameter.
:kwarg sixth: The sixth parameter.
:kwparam seventh: The seventh parameter.";

        assert_snapshot!(Formatter::new(docstring).render_field_lists(), @"
        ## Parameters
        `first`: The first parameter.
        `second`: The second parameter.
        `third`: The third parameter.
        `fourth`: The fourth parameter.
        `fifth`: The fifth parameter.
        `sixth`: The sixth parameter.
        `seventh`: The seventh parameter.
        ");
    }

    #[test]
    fn field_lists_render_sphinx_keyword_and_paramtype_aliases_as_markdown() {
        let docstring = "\
:kwarg timeout: Maximum wait in seconds.
:paramtype timeout: float
:kwparam retries: Number of retry attempts.
:paramtype retries: int";

        assert_snapshot!(Formatter::new(docstring).render_field_lists(), @"
        ## Parameters
        `timeout` (`float`): Maximum wait in seconds.
        `retries` (`int`): Number of retry attempts.
        ");
    }

    #[test]
    fn field_lists_ignore_parameters_without_names_after_normalization() {
        let docstring = "\
:param **: Missing a parameter name.
:type **: str";

        assert_snapshot!(Formatter::new(docstring).render_field_lists(), @"
        :param **: Missing a parameter name.
        :type **: str
        ");

        assert!(parameter_documentation(docstring).is_empty());
    }

    #[test]
    fn field_lists_render_raises_as_markdown_sections() {
        let docstring = "\
Checks a value.

:raises ValueError: If the value is invalid.
    Validation happens before any work starts.
:exception RuntimeError: If the system is unavailable.
:except OSError: If the file cannot be read.
:raise: If validation fails without a concrete type.";

        assert_snapshot!(Formatter::new(docstring).render_field_lists(), @"
        Checks a value.

        ## Raises
        `ValueError`: If the value is invalid.
            Validation happens before any work starts.
        `RuntimeError`: If the system is unavailable.
        `OSError`: If the file cannot be read.
        If validation fails without a concrete type.
        ");
    }

    #[test]
    fn field_lists_render_block_descriptions_on_new_lines() {
        let docstring = "\
:param example:
    ```python
    print('example')
    ```
:param prompt:
    >>> print('prompt')";

        assert_snapshot!(Formatter::new(docstring).render_field_lists(), @r#"
        ## Parameters
        `example`:
        ```python
        print('example')
        ```
        `prompt`:
        >>> print('prompt')
        "#);
    }

    #[test]
    fn field_lists_in_markdown_fences_are_preserved() {
        let docstring = "\
Example input:

```text
:param foo: This is sample input
:returns bar: This is sample output
```

:param real: Real parameter";

        assert_snapshot!(Formatter::new(docstring).render_field_lists(), @"
        Example input:

        ```text
        :param foo: This is sample input
        :returns bar: This is sample output
        ```

        ## Parameters
        `real`: Real parameter
        ");
    }

    #[test]
    fn field_lists_in_doctests_are_preserved() {
        let docstring = "\
Example output:

>>> print(\"field list\")
:param foo: This is sample output

:param real: Real parameter";

        assert_snapshot!(Formatter::new(docstring).render_field_lists(), @"
        Example output:

        >>> print(\"field list\")
        :param foo: This is sample output

        ## Parameters
        `real`: Real parameter
        ");
    }

    fn parameter_documentation(docstring: &str) -> HashMap<String, String> {
        Parser::new(docstring)
            .parameter_documentation()
            .into_iter()
            .map(|parameter| (parameter.name, parameter.description))
            .collect()
    }
}
