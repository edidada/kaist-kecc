//! # Homework: IR Generation
//!
//! The goal of this homework is to translate the components of a C file into KECC IR. While doing
//! so, you will familarize yourself with the structure of KECC IR, and understand the semantics of
//! C in terms of KECC.
//!
//! We highly recommend checking out the [slides][slides] and [github repo][github-qna-irgen] for
//! useful information.
//!
//! ## Guide
//!
//! ### High Level Guide
//!
//! Please watch the following video from 2020 along the lecture slides.
//! - [Intermediate Representation][ir]
//! - [IRgen (Overview)][irgen-overview]
//!
//! ### Coding Guide
//!
//! We highly recommend you copy-and-paste the code given in the following lecture videos from 2020:
//! - [IRgen (Code, Variable Declaration)][irgen-var-decl]
//! - [IRgen (Code, Function Definition)][irgen-func-def]
//! - [IRgen (Code, Statement 1)][irgen-stmt-1]
//! - [IRgen (Code, Statement 2)][irgen-stmt-2]
//!
//! The skeleton code roughly consists of the code for the first two videos, but you should still
//! watch them to have an idea of what the code is like.
//!
//! [slides]: https://docs.google.com/presentation/d/1SqtU-Cn60Sd1jkbO0OSsRYKPMIkul0eZoYG9KpMugFE/edit?usp=sharing
//! [ir]: https://youtu.be/7CY_lX5ZroI
//! [irgen-overview]: https://youtu.be/YPtnXlKDSYo
//! [irgen-var-decl]: https://youtu.be/HjARCUoK08s
//! [irgen-func-def]: https://youtu.be/Rszt9x0Xu_0
//! [irgen-stmt-1]: https://youtu.be/jFahkyxm994
//! [irgen-stmt-2]: https://youtu.be/UkaXaNw462U
//! [github-qna-irgen]: https://github.com/kaist-cp/cs420/labels/homework%20-%20irgen
use core::cmp::Ordering;
use core::convert::TryFrom;
use core::{fmt, mem};
use std::collections::{BTreeMap, HashMap};
use std::ops::Deref;

use itertools::izip;
use lang_c::ast::*;
use lang_c::driver::Parse;
use lang_c::span::Node;
use thiserror::Error;

use crate::ir::{DtypeError, HasDtype, Named};
use crate::write_base::WriteString;
use crate::*;

#[derive(Debug)]
pub struct IrgenError {
    pub code: String,
    pub message: IrgenErrorMessage,
}

impl IrgenError {
    pub fn new(code: String, message: IrgenErrorMessage) -> Self {
        Self { code, message }
    }
}

impl fmt::Display for IrgenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "error: {}\r\n\r\ncode: {}", self.message, self.code)
    }
}

/// Error format when a compiler error happens.
///
/// Feel free to add more kinds of errors.
#[derive(Debug, PartialEq, Eq, Error)]
pub enum IrgenErrorMessage {
    /// For uncommon error
    #[error("{message}")]
    Misc { message: String },
    #[error("called object `{callee:?}` is not a function or function pointer")]
    NeedFunctionOrFunctionPointer { callee: ir::Operand },
    #[error("redefinition, `{name}`")]
    Redefinition { name: String },
    #[error("`{dtype}` conflicts prototype's dtype, `{protorype_dtype}`")]
    ConflictingDtype {
        dtype: ir::Dtype,
        protorype_dtype: ir::Dtype,
    },
    #[error("{dtype_error}")]
    InvalidDtype { dtype_error: DtypeError },
    #[error("l-value required as {message}")]
    RequireLvalue { message: String },
}

/// A C file going through IR generation.
#[derive(Default, Debug)]
pub struct Irgen {
    /// Declarations made in the C file (e.g, global variables and functions)
    decls: BTreeMap<String, ir::Declaration>,
    /// Type definitions made in the C file (e.g, typedef my_type = int;)
    typedefs: HashMap<String, ir::Dtype>,
    /// Structs defined in the C file,
    // TODO: explain how to use this.
    structs: HashMap<String, Option<ir::Dtype>>,
    /// Temporary counter for anonymous structs. One should not need to use this any more.
    struct_tempid_counter: usize,
}

impl Translate<Parse> for Irgen {
    type Target = ir::TranslationUnit;
    type Error = IrgenError;

    fn translate(&mut self, source: &Parse) -> Result<Self::Target, Self::Error> {
        self.translate(&source.unit)
    }
}

impl Translate<TranslationUnit> for Irgen {
    type Target = ir::TranslationUnit;
    type Error = IrgenError;

    fn translate(&mut self, source: &TranslationUnit) -> Result<Self::Target, Self::Error> {
        for ext_decl in &source.0 {
            match &ext_decl.node {
                ExternalDeclaration::Declaration(var) => {
                    self.add_declaration(&var.node)?;
                }
                ExternalDeclaration::StaticAssert(_) => {
                    panic!("ExternalDeclaration::StaticAssert is unsupported")
                }
                ExternalDeclaration::FunctionDefinition(func) => {
                    self.add_function_definition(&func.node)?;
                }
            }
        }

        let decls = mem::take(&mut self.decls);
        let structs = mem::take(&mut self.structs);
        Ok(Self::Target { decls, structs })
    }
}

impl Irgen {
    const BID_INIT: ir::BlockId = ir::BlockId(0);
    // `0` is used to create `BID_INIT`
    const BID_COUNTER_INIT: usize = 1;
    const TEMPID_COUNTER_INIT: usize = 0;

    /// Add a declaration. It can be either a struct, typedef, or a variable.
    fn add_declaration(&mut self, source: &Declaration) -> Result<(), IrgenError> {
        let (base_dtype, is_typedef) =
            ir::Dtype::try_from_ast_declaration_specifiers(&source.specifiers).map_err(|e| {
                IrgenError::new(
                    format!("{source:#?}"),
                    IrgenErrorMessage::InvalidDtype { dtype_error: e },
                )
            })?;
        let base_dtype = base_dtype.resolve_typedefs(&self.typedefs).map_err(|e| {
            IrgenError::new(
                format!("{source:#?}"),
                IrgenErrorMessage::InvalidDtype { dtype_error: e },
            )
        })?;

        let base_dtype = if let ir::Dtype::Struct { name, fields, .. } = &base_dtype {
            if let Some(name) = name {
                let _ = self.structs.entry(name.to_string()).or_insert(None);
            }

            if fields.is_some() {
                base_dtype
                    .resolve_structs(&mut self.structs, &mut self.struct_tempid_counter)
                    .map_err(|e| {
                        IrgenError::new(
                            format!("{source:#?}"),
                            IrgenErrorMessage::InvalidDtype { dtype_error: e },
                        )
                    })?
            } else {
                base_dtype
            }
        } else {
            base_dtype
        };

        for init_decl in &source.declarators {
            let declarator = &init_decl.node.declarator.node;
            let name = name_of_declarator(declarator);
            let dtype = base_dtype
                .clone()
                .with_ast_declarator(declarator)
                .map_err(|e| {
                    IrgenError::new(
                        format!("{source:#?}"),
                        IrgenErrorMessage::InvalidDtype { dtype_error: e },
                    )
                })?
                .deref()
                .clone();
            let dtype = dtype.resolve_typedefs(&self.typedefs).map_err(|e| {
                IrgenError::new(
                    format!("{source:#?}"),
                    IrgenErrorMessage::InvalidDtype { dtype_error: e },
                )
            })?;
            if !is_typedef && is_invalid_structure(&dtype, &self.structs) {
                return Err(IrgenError::new(
                    format!("{source:#?}"),
                    IrgenErrorMessage::Misc {
                        message: "incomplete struct type".to_string(),
                    },
                ));
            }

            if is_typedef {
                // Add new typedef if nothing has been declared before
                let prev_dtype = self
                    .typedefs
                    .entry(name.clone())
                    .or_insert_with(|| dtype.clone());

                if prev_dtype != &dtype {
                    return Err(IrgenError::new(
                        format!("{source:#?}"),
                        IrgenErrorMessage::ConflictingDtype {
                            dtype,
                            protorype_dtype: prev_dtype.clone(),
                        },
                    ));
                }

                continue;
            }

            // Creates a new declaration based on the dtype.
            let mut decl = ir::Declaration::try_from(dtype.clone()).map_err(|e| {
                IrgenError::new(
                    format!("{source:#?}"),
                    IrgenErrorMessage::InvalidDtype { dtype_error: e },
                )
            })?;

            // If `initializer` exists, convert initializer to a constant value
            if let Some(initializer) = init_decl.node.initializer.as_ref() {
                if !is_valid_initializer(&initializer.node, &dtype, &self.structs) {
                    return Err(IrgenError::new(
                        format!("{source:#?}"),
                        IrgenErrorMessage::Misc {
                            message: "initializer is not valid".to_string(),
                        },
                    ));
                }

                match &mut decl {
                    ir::Declaration::Variable {
                        initializer: var_initializer,
                        ..
                    } => {
                        if var_initializer.is_some() {
                            return Err(IrgenError::new(
                                format!("{source:#?}"),
                                IrgenErrorMessage::Redefinition { name },
                            ));
                        }
                        *var_initializer = Some(initializer.node.clone());
                    }
                    ir::Declaration::Function { .. } => {
                        return Err(IrgenError::new(
                            format!("{source:#?}"),
                            IrgenErrorMessage::Misc {
                                message: "illegal initializer (only variables can be initialized)"
                                    .to_string(),
                            },
                        ));
                    }
                }
            }

            self.add_decl(&name, decl)?;
        }

        Ok(())
    }

    /// Add a function definition.
    fn add_function_definition(&mut self, source: &FunctionDefinition) -> Result<(), IrgenError> {
        // Creates name and signature.
        let specifiers = &source.specifiers;
        let declarator = &source.declarator.node;

        let name = name_of_declarator(declarator);
        let name_of_params = name_of_params_from_function_declarator(declarator)
            .expect("declarator is not from function definition");

        let (base_dtype, is_typedef) = ir::Dtype::try_from_ast_declaration_specifiers(specifiers)
            .map_err(|e| {
            IrgenError::new(
                format!("specs: {specifiers:#?}\ndecl: {declarator:#?}"),
                IrgenErrorMessage::InvalidDtype { dtype_error: e },
            )
        })?;

        if is_typedef {
            return Err(IrgenError::new(
                format!("specs: {specifiers:#?}\ndecl: {declarator:#?}"),
                IrgenErrorMessage::Misc {
                    message: "function definition declared typedef".into(),
                },
            ));
        }

        let dtype = base_dtype
            .with_ast_declarator(declarator)
            .map_err(|e| {
                IrgenError::new(
                    format!("specs: {specifiers:#?}\ndecl: {declarator:#?}"),
                    IrgenErrorMessage::InvalidDtype { dtype_error: e },
                )
            })?
            .deref()
            .clone();
        let dtype = dtype.resolve_typedefs(&self.typedefs).map_err(|e| {
            IrgenError::new(
                format!("specs: {specifiers:#?}\ndecl: {declarator:#?}"),
                IrgenErrorMessage::InvalidDtype { dtype_error: e },
            )
        })?;

        let signature = ir::FunctionSignature::new(dtype.clone());

        // Adds new declaration if nothing has been declared before
        let decl = ir::Declaration::try_from(dtype).unwrap();
        self.add_decl(&name, decl)?;

        // Prepare scope for global variable
        let global_scope: HashMap<_, _> = self
            .decls
            .iter()
            .map(|(name, decl)| {
                let dtype = decl.dtype();
                let pointer = ir::Constant::global_variable(name.clone(), dtype);
                let operand = ir::Operand::constant(pointer);
                (name.clone(), operand)
            })
            .collect();

        // Prepares for irgen pass.
        let mut irgen = IrgenFunc {
            return_type: signature.ret.clone(),
            bid_init: Irgen::BID_INIT,
            phinodes_init: Vec::new(),
            allocations: Vec::new(),
            blocks: BTreeMap::new(),
            bid_counter: Irgen::BID_COUNTER_INIT,
            tempid_counter: Irgen::TEMPID_COUNTER_INIT,
            typedefs: &self.typedefs,
            structs: &self.structs,
            // Initial symbol table has scope for global variable already
            symbol_table: vec![global_scope],
        };
        let mut context = Context::new(irgen.bid_init);

        // Enter variable scope for alloc registers matched with function parameters
        irgen.enter_scope();

        // Creates the init block that stores arguments.
        irgen
            .translate_parameter_decl(&signature, irgen.bid_init, &name_of_params, &mut context)
            .map_err(|e| {
                IrgenError::new(format!("specs: {specifiers:#?}\ndecl: {declarator:#?}"), e)
            })?;

        // Translates statement.
        irgen.translate_stmt(&source.statement.node, &mut context, None, None)?;

        // Creates the end block
        let ret = signature.ret.set_const(false);
        let value = if ret == ir::Dtype::unit() {
            ir::Operand::constant(ir::Constant::unit())
        } else if ret == ir::Dtype::INT {
            // If "main" function, default return value is `0` when return type is `int`
            if name == "main" {
                ir::Operand::constant(ir::Constant::int(0, ret))
            } else {
                ir::Operand::constant(ir::Constant::undef(ret))
            }
        } else {
            ir::Operand::constant(ir::Constant::undef(ret))
        };

        // Last Block of the function
        irgen.insert_block(context, ir::BlockExit::Return { value });

        // Exit variable scope created above
        irgen.exit_scope();

        let func_def = ir::FunctionDefinition {
            allocations: irgen.allocations,
            blocks: irgen.blocks,
            bid_init: irgen.bid_init,
        };

        let decl = self
            .decls
            .get_mut(&name)
            .unwrap_or_else(|| panic!("The declaration of `{name}` must exist"));
        if let ir::Declaration::Function { definition, .. } = decl {
            if definition.is_some() {
                return Err(IrgenError::new(
                    format!("specs: {specifiers:#?}\ndecl: {declarator:#?}"),
                    IrgenErrorMessage::Misc {
                        message: format!("the name `{name}` is defined multiple time"),
                    },
                ));
            }

            // Update function definition
            *definition = Some(func_def);
        } else {
            panic!("`{name}` must be function declaration")
        }

        Ok(())
    }

    /// Adds a possibly existing declaration.
    ///
    /// Returns error if the previous declearation is incompatible with `decl`.
    fn add_decl(&mut self, name: &str, decl: ir::Declaration) -> Result<(), IrgenError> {
        let Some(old_decl) = self.decls.insert(name.to_string(), decl.clone()) else {
            return Ok(());
        };

        // Check if type is conflicting for pre-declared one
        if !old_decl.is_compatible(&decl) {
            return Err(IrgenError::new(
                name.to_string(),
                IrgenErrorMessage::ConflictingDtype {
                    dtype: old_decl.dtype(),
                    protorype_dtype: decl.dtype(),
                },
            ));
        }

        Ok(())
    }
}

/// Storage for instructions up to the insertion of a block
#[derive(Debug)]
struct Context {
    /// The block id of the current context.
    bid: ir::BlockId,
    /// Current instructions of the block.
    instrs: Vec<Named<ir::Instruction>>,
}

impl Context {
    /// Create a new context with block number bid
    fn new(bid: ir::BlockId) -> Self {
        Self {
            bid,
            instrs: Vec::new(),
        }
    }

    // Adds `instr` to the current context.
    fn insert_instruction(
        &mut self,
        instr: ir::Instruction,
    ) -> Result<ir::Operand, IrgenErrorMessage> {
        let dtype = instr.dtype();
        self.instrs.push(Named::new(None, instr));

        Ok(ir::Operand::register(
            ir::RegisterId::temp(self.bid, self.instrs.len() - 1),
            dtype,
        ))
    }
}

/// A C function being translated.
struct IrgenFunc<'i> {
    /// return type of the function.
    return_type: ir::Dtype,
    /// initial block id for the function, typically 0.
    bid_init: ir::BlockId,
    /// arguments represented as initial phinodes. Order must be the same of that given in the C
    /// function.
    phinodes_init: Vec<Named<ir::Dtype>>,
    /// local allocations.
    allocations: Vec<Named<ir::Dtype>>,
    /// Map from block id to basic blocks
    blocks: BTreeMap<ir::BlockId, ir::Block>,
    /// current block id. `blocks` must have an entry for all ids less then this
    bid_counter: usize,
    /// current temporary id. Used to create temporary names in the IR for e.g,
    tempid_counter: usize,
    /// Usable definitions
    typedefs: &'i HashMap<String, ir::Dtype>,
    /// Usable structs
    // TODO: Add examples on how to use properly use this field.
    structs: &'i HashMap<String, Option<ir::Dtype>>,
    /// Current symbol table. The initial symbol table has the global variables.
    symbol_table: Vec<HashMap<String, ir::Operand>>,
}

impl IrgenFunc<'_> {
    /// Allocate a new block id.
    fn alloc_bid(&mut self) -> ir::BlockId {
        let bid = self.bid_counter;
        self.bid_counter += 1;
        ir::BlockId(bid)
    }

    /// Allocate a new temporary id.
    fn alloc_tempid(&mut self) -> String {
        let tempid = self.tempid_counter;
        self.tempid_counter += 1;
        format!("t{tempid}")
    }

    /// Create a new allocation with type given by `alloc`.
    fn insert_alloc(&mut self, alloc: Named<ir::Dtype>) -> ir::RegisterId {
        self.allocations.push(alloc);
        let id = self.allocations.len() - 1;
        ir::RegisterId::local(id)
    }

    /// Insert a new block `context` with exit instruction `exit`.
    ///
    /// # Panic
    ///
    /// Panics if another block with the same bid as `context` already existed.
    fn insert_block(&mut self, context: Context, exit: ir::BlockExit) {
        let block = ir::Block {
            phinodes: if context.bid == self.bid_init {
                self.phinodes_init.clone()
            } else {
                Vec::new()
            },
            instructions: context.instrs,
            exit,
        };
        if self.blocks.insert(context.bid, block).is_some() {
            panic!("the bid `{}` is defined multiple time", context.bid)
        }
    }

    /// Enter a scope and create a new symbol table entry, i.e, we are at a `{` in the function.
    fn enter_scope(&mut self) {
        self.symbol_table.push(HashMap::new());
    }

    /// Exit a scope and remove the a oldest symbol table entry. i.e, we are at a `}` in the
    /// function.
    ///
    /// # Panic
    ///
    /// Panics if there are no scopes to exit, i.e, the function has a unmatched `}`.
    fn exit_scope(&mut self) {
        let _unused = self.symbol_table.pop().unwrap();
        debug_assert!(!self.symbol_table.is_empty())
    }

    /// Inserts `var` with `value` to the current symbol table.
    ///
    /// Returns Ok() if the current scope has no previously-stored entry for a given variable.
    fn insert_symbol_table_entry(
        &mut self,
        var: String,
        value: ir::Operand,
    ) -> Result<(), IrgenErrorMessage> {
        let cur_scope = self
            .symbol_table
            .last_mut()
            .expect("symbol table has no valid scope");
        if cur_scope.insert(var.clone(), value).is_some() {
            return Err(IrgenErrorMessage::Redefinition { name: var });
        }

        Ok(())
    }

    fn expression_error(message: impl Into<String>) -> IrgenErrorMessage {
        IrgenErrorMessage::Misc {
            message: message.into(),
        }
    }

    fn cast_value(
        &mut self,
        value: ir::Operand,
        dtype: ir::Dtype,
        context: &mut Context,
    ) -> Result<ir::Operand, IrgenErrorMessage> {
        let dtype = dtype.set_const(false);
        if value.dtype().set_const(false) == dtype {
            return Ok(value);
        }
        if let ir::Operand::Constant(constant) = value {
            return Ok(ir::Operand::constant(constant.typecast(dtype)));
        }
        context.insert_instruction(ir::Instruction::TypeCast {
            value,
            target_dtype: dtype,
        })
    }

    fn offset_pointer(
        &mut self,
        ptr: ir::Operand,
        index: ir::Operand,
        context: &mut Context,
    ) -> Result<ir::Operand, IrgenErrorMessage> {
        let dtype = ptr.dtype();
        let inner = dtype
            .get_pointer_inner()
            .ok_or_else(|| Self::expression_error("pointer required"))?;
        let size = inner
            .size_align_of(self.structs)
            .map_err(|dtype_error| IrgenErrorMessage::InvalidDtype { dtype_error })?
            .0;
        let index = self.cast_value(index, ir::Dtype::LONG, context)?;
        let scale = ir::Operand::constant(ir::Constant::int(size as u128, ir::Dtype::LONG));
        let offset = context.insert_instruction(ir::Instruction::BinOp {
            op: BinaryOperator::Multiply,
            lhs: index,
            rhs: scale,
            dtype: ir::Dtype::LONG,
        })?;
        context.insert_instruction(ir::Instruction::GetElementPtr { ptr, offset, dtype })
    }

    fn load_or_decay(
        &mut self,
        ptr: ir::Operand,
        context: &mut Context,
    ) -> Result<ir::Operand, IrgenErrorMessage> {
        let dtype = ptr.dtype();
        match dtype.get_pointer_inner() {
            Some(ir::Dtype::Function { .. }) => Ok(ptr),
            Some(ir::Dtype::Array { inner, .. }) => {
                context.insert_instruction(ir::Instruction::GetElementPtr {
                    ptr,
                    offset: ir::Operand::constant(ir::Constant::int(0, ir::Dtype::LONG)),
                    dtype: ir::Dtype::pointer(inner.deref().clone()),
                })
            }
            _ => context.insert_instruction(ir::Instruction::Load { ptr }),
        }
    }

    fn translate_lvalue(
        &mut self,
        expression: &Expression,
        context: &mut Context,
    ) -> Result<ir::Operand, IrgenErrorMessage> {
        match expression {
            Expression::Identifier(name) => self
                .symbol_table
                .iter()
                .rev()
                .find_map(|scope| scope.get(&name.node.name).cloned())
                .ok_or_else(|| {
                    Self::expression_error(format!("unknown identifier {}", name.node.name))
                }),
            Expression::UnaryOperator(unary)
                if unary.node.operator.node == UnaryOperator::Indirection =>
            {
                self.translate_expr(&unary.node.operand.node, context)
            }
            Expression::BinaryOperator(binary)
                if binary.node.operator.node == BinaryOperator::Index =>
            {
                let left = self.translate_expr(&binary.node.lhs.node, context)?;
                let right = self.translate_expr(&binary.node.rhs.node, context)?;
                if left.dtype().get_pointer_inner().is_some() {
                    self.offset_pointer(left, right, context)
                } else {
                    self.offset_pointer(right, left, context)
                }
            }
            Expression::Member(member) => {
                let ptr = if member.node.operator.node == MemberOperator::Direct {
                    match self.translate_lvalue(&member.node.expression.node, context) {
                        Ok(pointer) => pointer,
                        Err(_) => {
                            let value =
                                self.translate_expr(&member.node.expression.node, context)?;
                            let dtype = value.dtype();
                            let name = self.alloc_tempid();
                            let local = self.insert_alloc(Named::new(Some(name), dtype.clone()));
                            let pointer = ir::Operand::register(local, ir::Dtype::pointer(dtype));
                            let _stored = context.insert_instruction(ir::Instruction::Store {
                                ptr: pointer.clone(),
                                value,
                            })?;
                            pointer
                        }
                    }
                } else {
                    self.translate_expr(&member.node.expression.node, context)?
                };
                let dtype = ptr.dtype();
                let structure = dtype
                    .get_pointer_inner()
                    .ok_or_else(|| Self::expression_error("struct pointer required"))?;
                let (offset, field) = structure
                    .get_offset_struct_field(&member.node.identifier.node.name, self.structs)
                    .ok_or_else(|| Self::expression_error("unknown struct member"))?;
                context.insert_instruction(ir::Instruction::GetElementPtr {
                    ptr,
                    offset: ir::Operand::constant(ir::Constant::int(
                        offset as u128,
                        ir::Dtype::LONG,
                    )),
                    dtype: ir::Dtype::pointer(field),
                })
            }
            _ => Err(IrgenErrorMessage::RequireLvalue {
                message: "assignment or address operand".into(),
            }),
        }
    }

    fn arithmetic_type(lhs: &ir::Dtype, rhs: &ir::Dtype) -> ir::Dtype {
        if lhs.get_float_width().is_some() || rhs.get_float_width().is_some() {
            return ir::Dtype::float(
                lhs.get_float_width()
                    .unwrap_or(0)
                    .max(rhs.get_float_width().unwrap_or(0)),
            );
        }
        let left_width = lhs.get_int_width().unwrap_or(32).max(32);
        let right_width = rhs.get_int_width().unwrap_or(32).max(32);
        let left_signed =
            lhs.get_int_width().is_some_and(|width| width < 32) || lhs.is_int_signed();
        let right_signed =
            rhs.get_int_width().is_some_and(|width| width < 32) || rhs.is_int_signed();
        let signed = match left_width.cmp(&right_width) {
            std::cmp::Ordering::Equal => left_signed && right_signed,
            std::cmp::Ordering::Greater => left_signed,
            std::cmp::Ordering::Less => right_signed,
        };
        ir::Dtype::int(left_width.max(right_width)).set_signed(signed)
    }

    fn unevaluated_type(
        &mut self,
        expression: &Expression,
    ) -> Result<ir::Dtype, IrgenErrorMessage> {
        let mut context = Context::new(self.alloc_bid());
        let dtype = if matches!(
            expression,
            Expression::Identifier(_) | Expression::Member(_)
        ) || matches!(expression, Expression::BinaryOperator(binary) if binary.node.operator.node == BinaryOperator::Index)
        {
            self.translate_lvalue(expression, &mut context)?
                .dtype()
                .get_pointer_inner()
                .cloned()
                .ok_or_else(|| Self::expression_error("invalid unevaluated lvalue"))?
        } else {
            self.translate_expr(expression, &mut context)?.dtype()
        };
        self.insert_block(context, ir::BlockExit::Unreachable);
        Ok(dtype)
    }

    fn translate_expr(
        &mut self,
        expression: &Expression,
        context: &mut Context,
    ) -> Result<ir::Operand, IrgenErrorMessage> {
        match expression {
            Expression::Constant(constant) => ir::Constant::try_from(&constant.node)
                .map(ir::Operand::constant)
                .map_err(|_| Self::expression_error("invalid constant")),
            Expression::Identifier(_) | Expression::Member(_) => {
                let ptr = self.translate_lvalue(expression, context)?;
                self.load_or_decay(ptr, context)
            }
            Expression::SizeOfTy(size) => {
                let dtype = ir::Dtype::try_from(&size.node.0.node)
                    .map_err(|dtype_error| IrgenErrorMessage::InvalidDtype { dtype_error })?
                    .resolve_typedefs(self.typedefs)
                    .map_err(|dtype_error| IrgenErrorMessage::InvalidDtype { dtype_error })?;
                let size = dtype
                    .size_align_of(self.structs)
                    .map_err(|dtype_error| IrgenErrorMessage::InvalidDtype { dtype_error })?
                    .0;
                Ok(ir::Operand::constant(ir::Constant::int(
                    size as u128,
                    ir::Dtype::LONG.set_signed(false),
                )))
            }
            Expression::SizeOfVal(size) => {
                let dtype = self.unevaluated_type(&size.node.0.node)?;
                let size = dtype
                    .size_align_of(self.structs)
                    .map_err(|dtype_error| IrgenErrorMessage::InvalidDtype { dtype_error })?
                    .0;
                Ok(ir::Operand::constant(ir::Constant::int(
                    size as u128,
                    ir::Dtype::LONG.set_signed(false),
                )))
            }
            Expression::AlignOf(alignment) => {
                let dtype = ir::Dtype::try_from(&alignment.node.0.node)
                    .map_err(|dtype_error| IrgenErrorMessage::InvalidDtype { dtype_error })?
                    .resolve_typedefs(self.typedefs)
                    .map_err(|dtype_error| IrgenErrorMessage::InvalidDtype { dtype_error })?;
                let align = dtype
                    .size_align_of(self.structs)
                    .map_err(|dtype_error| IrgenErrorMessage::InvalidDtype { dtype_error })?
                    .1;
                Ok(ir::Operand::constant(ir::Constant::int(
                    align as u128,
                    ir::Dtype::LONG.set_signed(false),
                )))
            }
            Expression::Comma(expressions) => {
                let mut value = ir::Operand::constant(ir::Constant::unit());
                for expression in expressions.iter() {
                    value = self.translate_expr(&expression.node, context)?;
                }
                Ok(value)
            }
            Expression::Cast(cast) => {
                let dtype = ir::Dtype::try_from(&cast.node.type_name.node)
                    .map_err(|dtype_error| IrgenErrorMessage::InvalidDtype { dtype_error })?
                    .resolve_typedefs(self.typedefs)
                    .map_err(|dtype_error| IrgenErrorMessage::InvalidDtype { dtype_error })?;
                let value = self.translate_expr(&cast.node.expression.node, context)?;
                self.cast_value(value, dtype, context)
            }
            Expression::UnaryOperator(unary) => {
                let unary = &unary.node;
                let op = &unary.operator.node;
                if *op == UnaryOperator::Address {
                    return self.translate_lvalue(&unary.operand.node, context);
                }
                if *op == UnaryOperator::Indirection {
                    let ptr = self.translate_expr(&unary.operand.node, context)?;
                    return context.insert_instruction(ir::Instruction::Load { ptr });
                }
                if matches!(
                    op,
                    UnaryOperator::PreIncrement
                        | UnaryOperator::PreDecrement
                        | UnaryOperator::PostIncrement
                        | UnaryOperator::PostDecrement
                ) {
                    let ptr = self.translate_lvalue(&unary.operand.node, context)?;
                    let old =
                        context.insert_instruction(ir::Instruction::Load { ptr: ptr.clone() })?;
                    let dtype = old.dtype();
                    let increasing = matches!(
                        op,
                        UnaryOperator::PreIncrement | UnaryOperator::PostIncrement
                    );
                    let new = if dtype.get_pointer_inner().is_some() {
                        let step = ir::Operand::constant(ir::Constant::int(
                            if increasing { 1 } else { u128::MAX },
                            ir::Dtype::LONG,
                        ));
                        self.offset_pointer(old.clone(), step, context)?
                    } else {
                        let one = ir::Operand::constant(if dtype.get_float_width().is_some() {
                            ir::Constant::float(1.0, dtype.clone())
                        } else {
                            ir::Constant::int(1, dtype.clone())
                        });
                        context.insert_instruction(ir::Instruction::BinOp {
                            op: if increasing {
                                BinaryOperator::Plus
                            } else {
                                BinaryOperator::Minus
                            },
                            lhs: old.clone(),
                            rhs: one,
                            dtype,
                        })?
                    };
                    let _stored = context.insert_instruction(ir::Instruction::Store {
                        ptr,
                        value: new.clone(),
                    })?;
                    return Ok(
                        if matches!(
                            op,
                            UnaryOperator::PostIncrement | UnaryOperator::PostDecrement
                        ) {
                            old
                        } else {
                            new
                        },
                    );
                }
                let operand = self.translate_expr(&unary.operand.node, context)?;
                if *op == UnaryOperator::Complement {
                    let dtype = Self::arithmetic_type(&operand.dtype(), &ir::Dtype::INT);
                    let operand = self.cast_value(operand, dtype.clone(), context)?;
                    let mask = ir::Operand::constant(ir::Constant::int(u128::MAX, dtype.clone()));
                    return context.insert_instruction(ir::Instruction::BinOp {
                        op: BinaryOperator::BitwiseXor,
                        lhs: operand,
                        rhs: mask,
                        dtype,
                    });
                }
                if *op == UnaryOperator::Negate {
                    let operand = self.truth_value(operand, context)?;
                    let value = context.insert_instruction(ir::Instruction::UnaryOp {
                        op: op.clone(),
                        operand,
                        dtype: ir::Dtype::BOOL,
                    })?;
                    return self.cast_value(value, ir::Dtype::INT, context);
                }
                let dtype = if operand
                    .dtype()
                    .get_int_width()
                    .is_some_and(|width| width < 32)
                {
                    ir::Dtype::INT
                } else {
                    operand.dtype()
                };
                let operand = self.cast_value(operand, dtype.clone(), context)?;
                context.insert_instruction(ir::Instruction::UnaryOp {
                    op: op.clone(),
                    operand,
                    dtype,
                })
            }

            Expression::Conditional(choice) => {
                let condition = self.translate_expr(&choice.node.condition.node, context)?;
                let condition = self.truth_value(condition, context)?;
                let yes = self.alloc_bid();
                let no = self.alloc_bid();
                let merge = self.alloc_bid();
                self.finish_branch(context, condition, yes, no, yes);
                let first = self.translate_expr(&choice.node.then_expression.node, context)?;
                let first_context = mem::replace(context, Context::new(no));
                let second = self.translate_expr(&choice.node.else_expression.node, context)?;
                let dtype = if first.dtype().get_pointer_inner().is_some() {
                    first.dtype()
                } else {
                    Self::arithmetic_type(&first.dtype(), &second.dtype())
                };
                let local_name = self.alloc_tempid();
                let local = self.insert_alloc(Named::new(Some(local_name), dtype.clone()));
                let ptr = ir::Operand::register(local, ir::Dtype::pointer(dtype.clone()));
                let second = self.cast_value(second, dtype.clone(), context)?;
                let _stored = context.insert_instruction(ir::Instruction::Store {
                    ptr: ptr.clone(),
                    value: second,
                })?;
                let second_context = mem::replace(context, first_context);
                let first = self.cast_value(first, dtype, context)?;
                let _stored = context.insert_instruction(ir::Instruction::Store {
                    ptr: ptr.clone(),
                    value: first,
                })?;
                self.finish_jump(context, merge, merge);
                self.insert_block(
                    second_context,
                    ir::BlockExit::Jump {
                        arg: ir::JumpArg::new(merge, Vec::new()),
                    },
                );
                context.insert_instruction(ir::Instruction::Load { ptr })
            }
            Expression::BinaryOperator(binary) => {
                let binary = &binary.node;
                let op = binary.operator.node.clone();
                if op == BinaryOperator::Index {
                    let ptr = self.translate_lvalue(expression, context)?;
                    return self.load_or_decay(ptr, context);
                }

                if matches!(op, BinaryOperator::LogicalAnd | BinaryOperator::LogicalOr) {
                    let left = self.translate_expr(&binary.lhs.node, context)?;
                    let left = self.truth_value(left, context)?;
                    let evaluate = self.alloc_bid();
                    let skip = self.alloc_bid();
                    let merge = self.alloc_bid();
                    let local_name = self.alloc_tempid();
                    let local = self.insert_alloc(Named::new(Some(local_name), ir::Dtype::BOOL));
                    let ptr = ir::Operand::register(local, ir::Dtype::pointer(ir::Dtype::BOOL));
                    let is_and = op == BinaryOperator::LogicalAnd;
                    self.finish_branch(
                        context,
                        left,
                        if is_and { evaluate } else { skip },
                        if is_and { skip } else { evaluate },
                        evaluate,
                    );
                    let right = self.translate_expr(&binary.rhs.node, context)?;
                    let right = self.truth_value(right, context)?;
                    let _stored = context.insert_instruction(ir::Instruction::Store {
                        ptr: ptr.clone(),
                        value: right,
                    })?;
                    self.finish_jump(context, merge, skip);
                    let value = ir::Operand::constant(ir::Constant::int(
                        u128::from(!is_and),
                        ir::Dtype::BOOL,
                    ));
                    let _stored = context.insert_instruction(ir::Instruction::Store {
                        ptr: ptr.clone(),
                        value,
                    })?;
                    self.finish_jump(context, merge, merge);
                    let value = context.insert_instruction(ir::Instruction::Load { ptr })?;
                    return self.cast_value(value, ir::Dtype::INT, context);
                }
                let compound = match op {
                    BinaryOperator::AssignMultiply => Some(BinaryOperator::Multiply),
                    BinaryOperator::AssignDivide => Some(BinaryOperator::Divide),
                    BinaryOperator::AssignModulo => Some(BinaryOperator::Modulo),
                    BinaryOperator::AssignPlus => Some(BinaryOperator::Plus),
                    BinaryOperator::AssignMinus => Some(BinaryOperator::Minus),
                    BinaryOperator::AssignShiftLeft => Some(BinaryOperator::ShiftLeft),
                    BinaryOperator::AssignShiftRight => Some(BinaryOperator::ShiftRight),
                    BinaryOperator::AssignBitwiseAnd => Some(BinaryOperator::BitwiseAnd),
                    BinaryOperator::AssignBitwiseOr => Some(BinaryOperator::BitwiseOr),
                    BinaryOperator::AssignBitwiseXor => Some(BinaryOperator::BitwiseXor),
                    _ => None,
                };
                if let Some(operation) = compound {
                    let ptr = self.translate_lvalue(&binary.lhs.node, context)?;
                    let left =
                        context.insert_instruction(ir::Instruction::Load { ptr: ptr.clone() })?;
                    let right = self.translate_expr(&binary.rhs.node, context)?;
                    let dtype = Self::arithmetic_type(&left.dtype(), &right.dtype());
                    let original = left.dtype();
                    let lhs = self.cast_value(left, dtype.clone(), context)?;
                    let rhs = self.cast_value(right, dtype.clone(), context)?;
                    let value = context.insert_instruction(ir::Instruction::BinOp {
                        op: operation,
                        lhs,
                        rhs,
                        dtype,
                    })?;
                    let value = self.cast_value(value, original, context)?;
                    let _stored = context.insert_instruction(ir::Instruction::Store {
                        ptr,
                        value: value.clone(),
                    })?;
                    return Ok(value);
                }

                if op == BinaryOperator::Assign {
                    let ptr = self.translate_lvalue(&binary.lhs.node, context)?;
                    let value = self.translate_expr(&binary.rhs.node, context)?;
                    let dtype = ptr
                        .dtype()
                        .get_pointer_inner()
                        .cloned()
                        .ok_or_else(|| Self::expression_error("assignment requires pointer"))?;
                    let value = self.cast_value(value, dtype, context)?;
                    let _stored = context.insert_instruction(ir::Instruction::Store {
                        ptr,
                        value: value.clone(),
                    })?;
                    return Ok(value);
                }
                let lhs = self.translate_expr(&binary.lhs.node, context)?;
                let rhs = self.translate_expr(&binary.rhs.node, context)?;
                if matches!(op, BinaryOperator::Plus | BinaryOperator::Minus)
                    && lhs.dtype().get_pointer_inner().is_some()
                    && rhs.dtype().get_int_width().is_some()
                {
                    let rhs = if op == BinaryOperator::Minus {
                        let dtype = rhs.dtype();
                        context.insert_instruction(ir::Instruction::UnaryOp {
                            op: UnaryOperator::Minus,
                            operand: rhs,
                            dtype,
                        })?
                    } else {
                        rhs
                    };
                    return self.offset_pointer(lhs, rhs, context);
                }
                if op == BinaryOperator::Plus
                    && rhs.dtype().get_pointer_inner().is_some()
                    && lhs.dtype().get_int_width().is_some()
                {
                    return self.offset_pointer(rhs, lhs, context);
                }
                let dtype = Self::arithmetic_type(&lhs.dtype(), &rhs.dtype());
                let lhs = self.cast_value(lhs, dtype.clone(), context)?;
                let rhs = self.cast_value(rhs, dtype.clone(), context)?;
                let result = if matches!(
                    op,
                    BinaryOperator::Less
                        | BinaryOperator::Greater
                        | BinaryOperator::LessOrEqual
                        | BinaryOperator::GreaterOrEqual
                        | BinaryOperator::Equals
                        | BinaryOperator::NotEquals
                ) {
                    ir::Dtype::BOOL
                } else {
                    dtype
                };
                let comparison = result == ir::Dtype::BOOL;
                let value = context.insert_instruction(ir::Instruction::BinOp {
                    op,
                    lhs,
                    rhs,
                    dtype: result,
                })?;
                if comparison {
                    self.cast_value(value, ir::Dtype::INT, context)
                } else {
                    Ok(value)
                }
            }
            Expression::Call(call) => {
                let callee = self.translate_expr(&call.node.callee.node, context)?;
                let dtype = callee.dtype();
                let (ret, parameters) = dtype
                    .get_pointer_inner()
                    .and_then(ir::Dtype::get_function_inner)
                    .ok_or_else(|| IrgenErrorMessage::NeedFunctionOrFunctionPointer {
                        callee: callee.clone(),
                    })?;
                if parameters.len() != call.node.arguments.len() {
                    return Err(Self::expression_error("argument count mismatch"));
                }
                let mut args = Vec::with_capacity(parameters.len());
                for (expression, dtype) in call.node.arguments.iter().zip(parameters) {
                    let value = self.translate_expr(&expression.node, context)?;
                    args.push(self.cast_value(value, dtype.clone(), context)?);
                }
                context.insert_instruction(ir::Instruction::Call {
                    callee,
                    args,
                    return_type: ret.clone(),
                })
            }
            _ => Err(Self::expression_error(format!(
                "expression translation pending: {expression:?}"
            ))),
        }
    }

    fn initializer_fields(
        &self,
        dtype: &ir::Dtype,
    ) -> Result<Vec<(usize, ir::Dtype)>, IrgenErrorMessage> {
        let mut fields = Vec::new();
        match dtype {
            ir::Dtype::Array { inner, size } => {
                let stride = inner
                    .size_align_of(self.structs)
                    .map_err(|dtype_error| IrgenErrorMessage::InvalidDtype { dtype_error })?
                    .0;
                for index in 0..*size {
                    fields.push((index * stride, inner.deref().clone()));
                }
            }
            ir::Dtype::Struct { name, .. } => {
                let structure = name
                    .as_ref()
                    .and_then(|name| self.structs.get(name))
                    .and_then(Option::as_ref)
                    .unwrap_or(dtype);
                let members = structure
                    .get_struct_fields()
                    .and_then(Option::as_ref)
                    .ok_or_else(|| Self::expression_error("incomplete struct initializer"))?;
                let offsets = &structure
                    .get_struct_size_align_offsets()
                    .and_then(Option::as_ref)
                    .ok_or_else(|| Self::expression_error("missing struct layout"))?
                    .2;
                for (member, offset) in members.iter().zip(offsets) {
                    fields.push((*offset, member.deref().clone()));
                }
            }
            _ => return Err(Self::expression_error("expected aggregate initializer")),
        }
        Ok(fields)
    }

    fn initialize_elided(
        &mut self,
        ptr: ir::Operand,
        dtype: &ir::Dtype,
        items: &[Node<InitializerListItem>],
        context: &mut Context,
    ) -> Result<usize, IrgenErrorMessage> {
        let Some(item) = items.first() else {
            self.initialize_local(ptr, dtype, None, context)?;
            return Ok(0);
        };
        let initializer = &item.node.initializer.node;
        let aggregate = matches!(dtype, ir::Dtype::Array { .. } | ir::Dtype::Struct { .. });
        let whole_struct = if let (ir::Dtype::Struct { .. }, Initializer::Expression(expression)) =
            (dtype, initializer)
        {
            self.unevaluated_type(&expression.node)?.set_const(false)
                == dtype.clone().set_const(false)
        } else {
            false
        };
        if !aggregate || matches!(initializer, Initializer::List(_)) || whole_struct {
            self.initialize_local(ptr, dtype, Some(initializer), context)?;
            return Ok(1);
        }
        self.initialize_aggregate_items(ptr, dtype, items, context)
    }

    fn initialize_aggregate_items(
        &mut self,
        ptr: ir::Operand,
        dtype: &ir::Dtype,
        items: &[Node<InitializerListItem>],
        context: &mut Context,
    ) -> Result<usize, IrgenErrorMessage> {
        let mut consumed = 0;
        for (offset, field) in self.initializer_fields(dtype)? {
            let child = context.insert_instruction(ir::Instruction::GetElementPtr {
                ptr: ptr.clone(),
                offset: ir::Operand::constant(ir::Constant::int(offset as u128, ir::Dtype::LONG)),
                dtype: ir::Dtype::pointer(field.clone()),
            })?;
            consumed += self.initialize_elided(child, &field, &items[consumed..], context)?;
        }
        Ok(consumed)
    }

    fn initialize_local(
        &mut self,
        ptr: ir::Operand,
        dtype: &ir::Dtype,
        initializer: Option<&Initializer>,
        context: &mut Context,
    ) -> Result<(), IrgenErrorMessage> {
        if let Some(Initializer::Expression(expression)) = initializer {
            let value = self.translate_expr(&expression.node, context)?;
            let value = self.cast_value(value, dtype.clone(), context)?;
            let _stored = context.insert_instruction(ir::Instruction::Store { ptr, value })?;
            return Ok(());
        }
        let items = match initializer {
            Some(Initializer::List(items)) => items.as_slice(),
            _ => &[],
        };
        if matches!(dtype, ir::Dtype::Array { .. } | ir::Dtype::Struct { .. }) {
            let consumed = self.initialize_aggregate_items(ptr, dtype, items, context)?;
            if consumed != items.len() {
                return Err(Self::expression_error("too many aggregate initializers"));
            }
        } else if let Some(item) = items.first() {
            if items.len() > 1 {
                return Err(Self::expression_error("too many scalar initializers"));
            }
            self.initialize_local(ptr, dtype, Some(&item.node.initializer.node), context)?;
        } else {
            let value = ir::Operand::constant(
                ir::Constant::int(0, ir::Dtype::INT).typecast(dtype.clone().set_const(false)),
            );
            let _stored = context.insert_instruction(ir::Instruction::Store { ptr, value })?;
        }
        Ok(())
    }

    fn translate_local_decl(
        &mut self,
        declaration: &Declaration,
        context: &mut Context,
    ) -> Result<(), IrgenErrorMessage> {
        let (base, _) = ir::Dtype::try_from_ast_declaration_specifiers(&declaration.specifiers)
            .map_err(|dtype_error| IrgenErrorMessage::InvalidDtype { dtype_error })?;
        for declarator in &declaration.declarators {
            let name = name_of_declarator(&declarator.node.declarator.node);
            let dtype = base
                .clone()
                .with_ast_declarator(&declarator.node.declarator.node)
                .map_err(|dtype_error| IrgenErrorMessage::InvalidDtype { dtype_error })?
                .deref()
                .clone()
                .resolve_typedefs(self.typedefs)
                .map_err(|dtype_error| IrgenErrorMessage::InvalidDtype { dtype_error })?;
            let local = self.insert_alloc(Named::new(Some(name.clone()), dtype.clone()));
            let ptr = ir::Operand::register(local, ir::Dtype::pointer(dtype.clone()));
            self.insert_symbol_table_entry(name, ptr.clone())?;
            if let Some(initializer) = &declarator.node.initializer {
                self.initialize_local(ptr, &dtype, Some(&initializer.node), context)?;
            }
        }
        Ok(())
    }

    fn truth_value(
        &mut self,
        value: ir::Operand,
        context: &mut Context,
    ) -> Result<ir::Operand, IrgenErrorMessage> {
        let zero = ir::Constant::int(0, ir::Dtype::INT).typecast(value.dtype());
        context.insert_instruction(ir::Instruction::BinOp {
            op: BinaryOperator::NotEquals,
            lhs: value,
            rhs: ir::Operand::constant(zero),
            dtype: ir::Dtype::BOOL,
        })
    }

    fn finish_jump(&mut self, context: &mut Context, target: ir::BlockId, next: ir::BlockId) {
        let completed = mem::replace(context, Context::new(next));
        self.insert_block(
            completed,
            ir::BlockExit::Jump {
                arg: ir::JumpArg::new(target, Vec::new()),
            },
        );
    }

    fn finish_branch(
        &mut self,
        context: &mut Context,
        condition: ir::Operand,
        yes: ir::BlockId,
        no: ir::BlockId,
        next: ir::BlockId,
    ) {
        let completed = mem::replace(context, Context::new(next));
        self.insert_block(
            completed,
            ir::BlockExit::ConditionalJump {
                condition,
                arg_then: ir::JumpArg::new(yes, Vec::new()),
                arg_else: ir::JumpArg::new(no, Vec::new()),
            },
        );
    }

    /// Transalte a C statement `stmt` under the current block `context`, with `continue` block
    /// `bid_continue` and break block `bid_break`.
    fn translate_stmt(
        &mut self,
        stmt: &Statement,
        context: &mut Context,
        bid_continue: Option<ir::BlockId>,
        bid_break: Option<ir::BlockId>,
    ) -> Result<(), IrgenError> {
        let result: Result<(), IrgenErrorMessage> = (|| {
            match stmt {
                Statement::Compound(items) => {
                    self.enter_scope();
                    for item in items {
                        match &item.node {
                            BlockItem::Statement(statement) => self
                                .translate_stmt(&statement.node, context, bid_continue, bid_break)
                                .map_err(|error| error.message)?,
                            BlockItem::Declaration(declaration) => {
                                self.translate_local_decl(&declaration.node, context)?
                            }
                            _ => return Err(Self::expression_error("unsupported block item")),
                        }
                    }
                    self.exit_scope();
                }
                Statement::Expression(expression) => {
                    if let Some(expression) = expression {
                        let _value = self.translate_expr(&expression.node, context)?;
                    }
                }
                Statement::If(statement) => {
                    let condition = self.translate_expr(&statement.node.condition.node, context)?;
                    let condition = self.truth_value(condition, context)?;
                    let yes = self.alloc_bid();
                    let no = self.alloc_bid();
                    let merge = self.alloc_bid();
                    self.finish_branch(context, condition, yes, no, yes);
                    self.translate_stmt(
                        &statement.node.then_statement.node,
                        context,
                        bid_continue,
                        bid_break,
                    )
                    .map_err(|error| error.message)?;
                    self.finish_jump(context, merge, no);
                    if let Some(otherwise) = &statement.node.else_statement {
                        self.translate_stmt(&otherwise.node, context, bid_continue, bid_break)
                            .map_err(|error| error.message)?;
                    }
                    self.finish_jump(context, merge, merge);
                }
                Statement::While(statement) => {
                    let test = self.alloc_bid();
                    let body = self.alloc_bid();
                    let after = self.alloc_bid();
                    self.finish_jump(context, test, test);
                    let condition =
                        self.translate_expr(&statement.node.expression.node, context)?;
                    let condition = self.truth_value(condition, context)?;
                    self.finish_branch(context, condition, body, after, body);
                    self.translate_stmt(
                        &statement.node.statement.node,
                        context,
                        Some(test),
                        Some(after),
                    )
                    .map_err(|error| error.message)?;
                    self.finish_jump(context, test, after);
                }
                Statement::DoWhile(statement) => {
                    let body = self.alloc_bid();
                    let test = self.alloc_bid();
                    let after = self.alloc_bid();
                    self.finish_jump(context, body, body);
                    self.translate_stmt(
                        &statement.node.statement.node,
                        context,
                        Some(test),
                        Some(after),
                    )
                    .map_err(|error| error.message)?;
                    self.finish_jump(context, test, test);
                    let condition =
                        self.translate_expr(&statement.node.expression.node, context)?;
                    let condition = self.truth_value(condition, context)?;
                    self.finish_branch(context, condition, body, after, after);
                }
                Statement::For(statement) => {
                    self.enter_scope();
                    match &statement.node.initializer.node {
                        ForInitializer::Empty => (),
                        ForInitializer::Expression(expression) => {
                            let _value = self.translate_expr(&expression.node, context)?;
                        }
                        ForInitializer::Declaration(declaration) => {
                            self.translate_local_decl(&declaration.node, context)?
                        }
                        _ => return Err(Self::expression_error("unsupported for initializer")),
                    }
                    let test = self.alloc_bid();
                    let body = self.alloc_bid();
                    let step = self.alloc_bid();
                    let after = self.alloc_bid();
                    self.finish_jump(context, test, test);
                    if let Some(condition) = &statement.node.condition {
                        let condition = self.translate_expr(&condition.node, context)?;
                        let condition = self.truth_value(condition, context)?;
                        self.finish_branch(context, condition, body, after, body);
                    } else {
                        self.finish_jump(context, body, body);
                    }
                    self.translate_stmt(
                        &statement.node.statement.node,
                        context,
                        Some(step),
                        Some(after),
                    )
                    .map_err(|error| error.message)?;
                    self.finish_jump(context, step, step);
                    if let Some(expression) = &statement.node.step {
                        let _value = self.translate_expr(&expression.node, context)?;
                    }
                    self.finish_jump(context, test, after);
                    self.exit_scope();
                }
                Statement::Switch(statement) => {
                    let value = self.translate_expr(&statement.node.expression.node, context)?;
                    let after = self.alloc_bid();
                    let Statement::Compound(items) = &statement.node.statement.node else {
                        return Err(Self::expression_error("switch requires compound body"));
                    };
                    let mut arms = Vec::new();
                    let mut cases = Vec::new();
                    let mut default = ir::JumpArg::new(after, Vec::new());
                    for item in items {
                        let BlockItem::Statement(label) = &item.node else {
                            return Err(Self::expression_error("switch requires case labels"));
                        };
                        let Statement::Labeled(label) = &label.node else {
                            return Err(Self::expression_error("switch requires case labels"));
                        };
                        let bid = self.alloc_bid();
                        match &label.node.label.node {
                            Label::Case(expression) => {
                                let constant = ir::Constant::try_from(&expression.node)
                                    .map_err(|_| Self::expression_error("nonconstant switch case"))?
                                    .typecast(value.dtype());
                                cases.push((constant, ir::JumpArg::new(bid, Vec::new())));
                            }
                            Label::Default => default = ir::JumpArg::new(bid, Vec::new()),
                            _ => return Err(Self::expression_error("unsupported switch label")),
                        }
                        arms.push((bid, &label.node.statement.node));
                    }
                    let first = arms.first().map_or(after, |(bid, _)| *bid);
                    let completed = mem::replace(context, Context::new(first));
                    self.insert_block(
                        completed,
                        ir::BlockExit::Switch {
                            value,
                            default,
                            cases,
                        },
                    );
                    for (index, (_, body)) in arms.iter().enumerate() {
                        self.translate_stmt(body, context, bid_continue, Some(after))
                            .map_err(|error| error.message)?;
                        let next = arms.get(index + 1).map_or(after, |(bid, _)| *bid);
                        self.finish_jump(context, after, next);
                    }
                }
                Statement::Continue | Statement::Break => {
                    let target = if matches!(stmt, Statement::Continue) {
                        bid_continue
                    } else {
                        bid_break
                    }
                    .ok_or_else(|| {
                        Self::expression_error("break/continue outside loop or switch")
                    })?;
                    let next = self.alloc_bid();
                    self.finish_jump(context, target, next);
                }
                Statement::Return(expression) => {
                    let value = if let Some(expression) = expression {
                        let value = self.translate_expr(&expression.node, context)?;
                        self.cast_value(value, self.return_type.clone(), context)?
                    } else {
                        ir::Operand::constant(ir::Constant::unit())
                    };
                    let next = self.alloc_bid();
                    let completed = mem::replace(context, Context::new(next));
                    self.insert_block(completed, ir::BlockExit::Return { value });
                }
                _ => {
                    return Err(Self::expression_error(format!(
                        "statement translation pending: {stmt:?}"
                    )));
                }
            }
            Ok(())
        })();
        result.map_err(|message| IrgenError::new(format!("{stmt:?}"), message))
    }

    /// Translate initial parameter declarations of the functions to IR.
    ///
    /// For example, given the following C function from [`foo.c`][foo]:
    ///
    /// ```C
    /// int foo(int x, int y, int z) {
    ///    if (x == y) {
    ///       return y;
    ///    } else {
    ///       return z;
    ///    }
    /// }
    /// ```
    ///
    /// The IR before this function looks roughly as follows:
    ///
    /// ```text
    /// fun i32 @foo (i32, i32, i32) {
    ///   init:
    ///     bid: b0
    ///     allocations:
    ///
    ///   block b0:
    ///     %b0:p0:i32:x
    ///     %b0:p1:i32:y
    ///     %b0:p2:i32:z
    ///   ...
    /// ```
    ///
    /// With the following arguments :
    ///
    /// ```ignore
    /// signature = FunctionSignature { ret: ir::INT, params: vec![ir::INT, ir::INT, ir::INT] }
    /// bid_init = 0
    /// name_of_params = ["x", "y", "z"]
    /// context = // omitted
    /// ```
    ///
    /// The resulting IR after this function should be roughly follows :
    ///
    /// ```text
    /// fun i32 @foo (i32, i32, i32) {
    ///   init:
    ///     bid: b0
    ///     allocations:
    ///       %l0:i32:x
    ///       %l1:i32:y
    ///       %l2:i32:z
    ///
    ///   block b0:
    ///     %b0:p0:i32:x
    ///     %b0:p1:i32:y
    ///     %b0:p2:i32:z
    ///     %b0:i0:unit = store %b0:p0:i32 %l0:i32*
    ///     %b0:i1:unit = store %b0:p1:i32 %l1:i32*
    ///     %b0:i2:unit = store %b0:p2:i32 %l2:i32*
    ///   ...
    /// ```
    ///
    /// In particular, note that it is added to the local allocation list and store them to the
    /// initial phinodes.
    ///
    /// Note that the resulting IR is **a** solution. If you can think of a better way to
    /// translate parameters, feel free to do so.
    ///
    /// [foo]: https://github.com/kaist-cp/kecc-public/blob/main/examples/c/foo.c
    fn translate_parameter_decl(
        &mut self,
        signature: &ir::FunctionSignature,
        bid_init: ir::BlockId,
        name_of_params: &[String],
        context: &mut Context,
    ) -> Result<(), IrgenErrorMessage> {
        for (index, (dtype, name)) in signature.params.iter().zip(name_of_params).enumerate() {
            self.phinodes_init
                .push(Named::new(Some(name.clone()), dtype.clone()));
            let local = self.insert_alloc(Named::new(Some(name.clone()), dtype.clone()));
            let pointer = ir::Operand::register(local, ir::Dtype::pointer(dtype.clone()));
            let value = ir::Operand::register(ir::RegisterId::arg(bid_init, index), dtype.clone());
            let _stored = context.insert_instruction(ir::Instruction::Store {
                ptr: pointer.clone(),
                value,
            })?;
            self.insert_symbol_table_entry(name.clone(), pointer)?;
        }
        Ok(())
    }
}

#[inline]
fn name_of_declarator(declarator: &Declarator) -> String {
    let declarator_kind = &declarator.kind;
    match &declarator_kind.node {
        DeclaratorKind::Abstract => panic!("DeclaratorKind::Abstract is unsupported"),
        DeclaratorKind::Identifier(identifier) => identifier.node.name.clone(),
        DeclaratorKind::Declarator(declarator) => name_of_declarator(&declarator.node),
    }
}

#[inline]
fn name_of_params_from_function_declarator(declarator: &Declarator) -> Option<Vec<String>> {
    let declarator_kind = &declarator.kind;
    match &declarator_kind.node {
        DeclaratorKind::Abstract => panic!("DeclaratorKind::Abstract is unsupported"),
        DeclaratorKind::Identifier(_) => {
            name_of_params_from_derived_declarators(&declarator.derived)
        }
        DeclaratorKind::Declarator(next_declarator) => {
            name_of_params_from_function_declarator(&next_declarator.node)
                .or_else(|| name_of_params_from_derived_declarators(&declarator.derived))
        }
    }
}

#[inline]
fn name_of_params_from_derived_declarators(
    derived_decls: &[Node<DerivedDeclarator>],
) -> Option<Vec<String>> {
    for derived_decl in derived_decls {
        match &derived_decl.node {
            DerivedDeclarator::Function(func_decl) => {
                let name_of_params = func_decl
                    .node
                    .parameters
                    .iter()
                    .map(|p| name_of_parameter_declaration(&p.node))
                    .collect::<Option<Vec<_>>>()
                    .unwrap_or_default();
                return Some(name_of_params);
            }
            DerivedDeclarator::KRFunction(_kr_func_decl) => {
                // K&R function is allowed only when it has no parameter
                return Some(Vec::new());
            }
            _ => (),
        };
    }

    None
}

#[inline]
fn name_of_parameter_declaration(parameter_declaration: &ParameterDeclaration) -> Option<String> {
    let declarator = parameter_declaration.declarator.as_ref()?;
    Some(name_of_declarator(&declarator.node))
}

#[inline]
fn is_valid_initializer(
    initializer: &Initializer,
    dtype: &ir::Dtype,
    structs: &HashMap<String, Option<ir::Dtype>>,
) -> bool {
    match initializer {
        Initializer::Expression(expr) => match dtype {
            ir::Dtype::Int { .. } | ir::Dtype::Float { .. } | ir::Dtype::Pointer { .. } => {
                match &expr.node {
                    Expression::Constant(_) => true,
                    Expression::UnaryOperator(unary) => matches!(
                        &unary.node.operator.node,
                        UnaryOperator::Minus | UnaryOperator::Plus
                    ),
                    _ => false,
                }
            }
            _ => false,
        },
        Initializer::List(items) => match dtype {
            ir::Dtype::Array { inner, .. } => items
                .iter()
                .all(|i| is_valid_initializer(&i.node.initializer.node, inner, structs)),
            ir::Dtype::Struct { name, .. } => {
                let name = name.as_ref().expect("struct should have its name");
                let struct_type = structs
                    .get(name)
                    .expect("struct type matched with `name` must exist")
                    .as_ref()
                    .expect("`struct_type` must have its definition");
                let fields = struct_type
                    .get_struct_fields()
                    .expect("`struct_type` must be struct type")
                    .as_ref()
                    .expect("`fields` must be `Some`");

                izip!(fields, items).all(|(f, i)| {
                    is_valid_initializer(&i.node.initializer.node, f.deref(), structs)
                })
            }
            _ => false,
        },
    }
}

#[inline]
fn is_invalid_structure(dtype: &ir::Dtype, structs: &HashMap<String, Option<ir::Dtype>>) -> bool {
    // When `dtype` is `Dtype::Struct`, `structs` has real definition of `dtype`
    if let ir::Dtype::Struct { name, fields, .. } = dtype {
        assert!(name.is_some() && fields.is_none());
        let name = name.as_ref().unwrap();
        structs.get(name).is_none_or(Option::is_none)
    } else {
        false
    }
}
