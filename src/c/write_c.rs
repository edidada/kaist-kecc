use std::io::{Result, Write};

use lang_c::ast::*;
use lang_c::span::Node;

use crate::write_base::*;

impl<T: WriteLine> WriteLine for Node<T> {
    fn write_line(&self, indent: usize, write: &mut dyn Write) -> Result<()> {
        self.node.write_line(indent, write)
    }
}

impl<T: WriteString> WriteString for Node<T> {
    fn write_string(&self) -> String {
        self.node.write_string()
    }
}

fn joined<T: WriteString>(items: &[T], separator: &str) -> String {
    items
        .iter()
        .map(WriteString::write_string)
        .collect::<Vec<_>>()
        .join(separator)
}

impl WriteLine for TranslationUnit {
    fn write_line(&self, indent: usize, write: &mut dyn Write) -> Result<()> {
        for declaration in &self.0 {
            match &declaration.node {
                ExternalDeclaration::Declaration(decl) => {
                    write_indent(indent, write)?;
                    writeln!(write, "{};", decl.write_string())?;
                }
                ExternalDeclaration::FunctionDefinition(definition) => {
                    let definition = &definition.node;
                    write_indent(indent, write)?;
                    writeln!(
                        write,
                        "{} {}",
                        joined(&definition.specifiers, " "),
                        definition.declarator.write_string()
                    )?;
                    definition.statement.write_line(indent, write)?;
                }
                _ => unreachable!("unsupported external declaration"),
            }
        }
        Ok(())
    }
}
impl WriteString for Identifier {
    fn write_string(&self) -> String {
        self.name.clone()
    }
}
impl WriteString for Declaration {
    fn write_string(&self) -> String {
        format!(
            "{} {}",
            joined(&self.specifiers, " "),
            joined(&self.declarators, ", ")
        )
    }
}
impl WriteString for InitDeclarator {
    fn write_string(&self) -> String {
        let mut text = self.declarator.write_string();
        if let Some(initializer) = &self.initializer {
            text.push_str(&format!(" = {}", initializer.write_string()));
        }
        text
    }
}
impl WriteString for Initializer {
    fn write_string(&self) -> String {
        match self {
            Self::Expression(expression) => expression.write_string(),
            Self::List(items) => format!("{{ {} }}", joined(items, ", ")),
        }
    }
}
impl WriteString for InitializerListItem {
    fn write_string(&self) -> String {
        assert!(self.designation.is_empty());
        self.initializer.write_string()
    }
}
impl WriteString for DeclarationSpecifier {
    fn write_string(&self) -> String {
        match self {
            Self::StorageClass(class) => match class.node {
                StorageClassSpecifier::Typedef => "typedef".into(),
                _ => unreachable!("unsupported storage class"),
            },
            Self::TypeSpecifier(specifier) => specifier.write_string(),
            Self::TypeQualifier(qualifier) => qualifier.write_string(),
            _ => unreachable!("unsupported declaration specifier"),
        }
    }
}
impl WriteString for SpecifierQualifier {
    fn write_string(&self) -> String {
        match self {
            Self::TypeSpecifier(specifier) => specifier.write_string(),
            Self::TypeQualifier(qualifier) => qualifier.write_string(),
            _ => unreachable!("unsupported specifier qualifier"),
        }
    }
}
impl WriteString for TypeQualifier {
    fn write_string(&self) -> String {
        match self {
            Self::Const => "const".into(),
            _ => unreachable!("unsupported qualifier"),
        }
    }
}
impl WriteString for TypeSpecifier {
    fn write_string(&self) -> String {
        match self {
            Self::Void => "void".into(),
            Self::Char => "char".into(),
            Self::Short => "short".into(),
            Self::Int => "int".into(),
            Self::Long => "long".into(),
            Self::Float => "float".into(),
            Self::Double => "double".into(),
            Self::Signed => "signed".into(),
            Self::Unsigned => "unsigned".into(),
            Self::Bool => "_Bool".into(),
            Self::TypedefName(name) => name.write_string(),
            Self::Struct(structure) => {
                let structure = &structure.node;
                let mut text = format!("struct {}", structure.identifier.write_string());
                if let Some(fields) = &structure.declarations {
                    text.push_str(" { ");
                    for field in fields {
                        match &field.node {
                            StructDeclaration::Field(field) => {
                                text.push_str(&joined(&field.node.specifiers, " "));
                                text.push(' ');
                                text.push_str(&joined(&field.node.declarators, ", "));
                                text.push_str("; ");
                            }
                            _ => unreachable!("unsupported struct declaration"),
                        }
                    }
                    text.push('}');
                }
                text
            }
            _ => unreachable!("unsupported type specifier"),
        }
    }
}
impl WriteString for StructDeclarator {
    fn write_string(&self) -> String {
        self.declarator.write_string()
    }
}
impl WriteString for Declarator {
    fn write_string(&self) -> String {
        let mut text = match &self.kind.node {
            DeclaratorKind::Abstract => String::new(),
            DeclaratorKind::Identifier(identifier) => identifier.write_string(),
            DeclaratorKind::Declarator(declarator) => format!("({})", declarator.write_string()),
        };
        for derived in &self.derived {
            match &derived.node {
                DerivedDeclarator::Pointer(qualifiers) => {
                    text = format!("* {} {}", joined(qualifiers, " "), text);
                }
                DerivedDeclarator::Array(array) => {
                    let size = match &array.node.size {
                        ArraySize::VariableExpression(expression) => expression.write_string(),
                        _ => unreachable!("unsupported array size"),
                    };
                    text.push_str(&format!("[{size}]"));
                }
                DerivedDeclarator::Function(function) => {
                    text.push_str(&format!("({})", joined(&function.node.parameters, ", ")));
                }
                DerivedDeclarator::KRFunction(parameters) => {
                    assert!(parameters.is_empty());
                    text.push_str("()");
                }
                _ => unreachable!("unsupported derived declarator"),
            }
        }
        text
    }
}
impl WriteString for PointerQualifier {
    fn write_string(&self) -> String {
        match self {
            Self::TypeQualifier(qualifier) => qualifier.write_string(),
            _ => unreachable!("unsupported pointer qualifier"),
        }
    }
}
impl WriteString for ParameterDeclaration {
    fn write_string(&self) -> String {
        format!(
            "{} {}",
            joined(&self.specifiers, " "),
            self.declarator.write_string()
        )
    }
}
impl WriteString for TypeName {
    fn write_string(&self) -> String {
        format!(
            "{} {}",
            joined(&self.specifiers, " "),
            self.declarator.write_string()
        )
    }
}
impl WriteString for Constant {
    fn write_string(&self) -> String {
        match self {
            Self::Integer(integer) => {
                let prefix = match integer.base {
                    IntegerBase::Decimal => "",
                    IntegerBase::Octal => "0",
                    IntegerBase::Hexadecimal => "0x",
                    IntegerBase::Binary => "0b",
                };
                let size = match integer.suffix.size {
                    IntegerSize::Int => "",
                    IntegerSize::Long => "L",
                    IntegerSize::LongLong => "LL",
                };
                format!(
                    "{prefix}{}{}{size}",
                    integer.number,
                    if integer.suffix.unsigned { "U" } else { "" }
                )
            }
            Self::Float(float) => {
                let prefix = match float.base {
                    FloatBase::Decimal => "",
                    FloatBase::Hexadecimal => "0x",
                };
                let suffix = match float.suffix.format {
                    FloatFormat::Float => "f",
                    FloatFormat::Double => "",
                    FloatFormat::LongDouble => "L",
                    _ => unreachable!("unsupported float"),
                };
                format!("{prefix}{}{suffix}", float.number)
            }
            Self::Character(character) => character.clone(),
        }
    }
}
impl WriteString for BinaryOperator {
    fn write_string(&self) -> String {
        match self {
            Self::Index => unreachable!("index has special syntax"),
            Self::Multiply => "*",
            Self::Divide => "/",
            Self::Modulo => "%",
            Self::Plus => "+",
            Self::Minus => "-",
            Self::ShiftLeft => "<<",
            Self::ShiftRight => ">>",
            Self::Less => "<",
            Self::Greater => ">",
            Self::LessOrEqual => "<=",
            Self::GreaterOrEqual => ">=",
            Self::Equals => "==",
            Self::NotEquals => "!=",
            Self::BitwiseAnd => "&",
            Self::BitwiseXor => "^",
            Self::BitwiseOr => "|",
            Self::LogicalAnd => "&&",
            Self::LogicalOr => "||",
            Self::Assign => "=",
            Self::AssignMultiply => "*=",
            Self::AssignDivide => "/=",
            Self::AssignModulo => "%=",
            Self::AssignPlus => "+=",
            Self::AssignMinus => "-=",
            Self::AssignShiftLeft => "<<=",
            Self::AssignShiftRight => ">>=",
            Self::AssignBitwiseAnd => "&=",
            Self::AssignBitwiseXor => "^=",
            Self::AssignBitwiseOr => "|=",
        }
        .into()
    }
}
impl WriteString for Expression {
    fn write_string(&self) -> String {
        match self {
            Self::Identifier(identifier) => identifier.write_string(),
            Self::Constant(constant) => constant.write_string(),
            Self::StringLiteral(strings) => strings.node.join(" "),
            Self::Member(member) => format!(
                "({}){}{}",
                member.node.expression.write_string(),
                if member.node.operator.node == MemberOperator::Direct {
                    "."
                } else {
                    "->"
                },
                member.node.identifier.write_string()
            ),
            Self::Call(call) => format!(
                "({})({})",
                call.node.callee.write_string(),
                joined(&call.node.arguments, ", ")
            ),
            Self::SizeOfTy(size) => format!("sizeof({})", size.node.0.write_string()),
            Self::SizeOfVal(size) => format!("sizeof({})", size.node.0.write_string()),
            Self::AlignOf(alignment) => format!("_Alignof({})", alignment.node.0.write_string()),
            Self::Cast(cast) => format!(
                "(({})({}))",
                cast.node.type_name.write_string(),
                cast.node.expression.write_string()
            ),
            Self::UnaryOperator(unary) => {
                let operand = unary.node.operand.write_string();
                match unary.node.operator.node {
                    UnaryOperator::PostIncrement => format!("(({operand})++)"),
                    UnaryOperator::PostDecrement => format!("(({operand})--)"),
                    ref operator => {
                        let op = match operator {
                            UnaryOperator::PreIncrement => "++",
                            UnaryOperator::PreDecrement => "--",
                            UnaryOperator::Address => "&",
                            UnaryOperator::Indirection => "*",
                            UnaryOperator::Plus => "+",
                            UnaryOperator::Minus => "-",
                            UnaryOperator::Complement => "~",
                            UnaryOperator::Negate => "!",
                            _ => unreachable!(),
                        };
                        format!("({op}({operand}))")
                    }
                }
            }
            Self::BinaryOperator(binary) => {
                let binary = &binary.node;
                if binary.operator.node == BinaryOperator::Index {
                    format!(
                        "({})[{}]",
                        binary.lhs.write_string(),
                        binary.rhs.write_string()
                    )
                } else {
                    format!(
                        "({} {} {})",
                        binary.lhs.write_string(),
                        binary.operator.write_string(),
                        binary.rhs.write_string()
                    )
                }
            }
            Self::Conditional(conditional) => format!(
                "({} ? {} : {})",
                conditional.node.condition.write_string(),
                conditional.node.then_expression.write_string(),
                conditional.node.else_expression.write_string()
            ),
            Self::Comma(expressions) => format!("({})", joined(expressions, ", ")),
            _ => unreachable!("unsupported expression"),
        }
    }
}
impl WriteLine for Statement {
    fn write_line(&self, indent: usize, write: &mut dyn Write) -> Result<()> {
        write_indent(indent, write)?;
        match self {
            Self::Compound(items) => {
                writeln!(write, "{{")?;
                for item in items {
                    match &item.node {
                        BlockItem::Declaration(declaration) => {
                            write_indent(indent + 1, write)?;
                            writeln!(write, "{};", declaration.write_string())?;
                        }
                        BlockItem::Statement(statement) => {
                            statement.write_line(indent + 1, write)?
                        }
                        _ => unreachable!("unsupported block item"),
                    }
                }
                write_indent(indent, write)?;
                writeln!(write, "}}")
            }
            Self::Expression(expression) => writeln!(write, "{};", expression.write_string()),
            Self::Return(expression) => writeln!(write, "return {};", expression.write_string()),
            Self::Continue => writeln!(write, "continue;"),
            Self::Break => writeln!(write, "break;"),
            Self::If(statement) => {
                writeln!(write, "if ({})", statement.node.condition.write_string())?;
                statement
                    .node
                    .then_statement
                    .write_line(indent + 1, write)?;
                if let Some(otherwise) = &statement.node.else_statement {
                    write_indent(indent, write)?;
                    writeln!(write, "else")?;
                    otherwise.write_line(indent + 1, write)?;
                }
                Ok(())
            }
            Self::Switch(statement) => {
                writeln!(
                    write,
                    "switch ({})",
                    statement.node.expression.write_string()
                )?;
                statement.node.statement.write_line(indent + 1, write)
            }
            Self::Labeled(statement) => {
                match &statement.node.label.node {
                    Label::Case(expression) => {
                        writeln!(write, "case {}:", expression.write_string())?
                    }
                    Label::Default => writeln!(write, "default:")?,
                    _ => unreachable!("unsupported label"),
                }
                statement.node.statement.write_line(indent + 1, write)
            }
            Self::While(statement) => {
                writeln!(
                    write,
                    "while ({})",
                    statement.node.expression.write_string()
                )?;
                statement.node.statement.write_line(indent + 1, write)
            }
            Self::DoWhile(statement) => {
                writeln!(write, "do")?;
                statement.node.statement.write_line(indent + 1, write)?;
                write_indent(indent, write)?;
                writeln!(
                    write,
                    "while ({});",
                    statement.node.expression.write_string()
                )
            }
            Self::For(statement) => {
                let initial = match &statement.node.initializer.node {
                    ForInitializer::Empty => String::new(),
                    ForInitializer::Expression(expression) => expression.write_string(),
                    ForInitializer::Declaration(declaration) => declaration.write_string(),
                    _ => unreachable!("unsupported for initializer"),
                };
                writeln!(
                    write,
                    "for ({}; {}; {})",
                    initial,
                    statement.node.condition.write_string(),
                    statement.node.step.write_string()
                )?;
                statement.node.statement.write_line(indent + 1, write)
            }
            _ => unreachable!("unsupported statement"),
        }
    }
}
