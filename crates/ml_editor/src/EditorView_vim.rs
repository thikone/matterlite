// SPDX-License-Identifier: AGPL-3.0-only
// Derived from warp-terminal `app/src/editor/view/mod.rs` (`impl VimHandler for EditorView` and
// the Vim helpers of `EditorView`) @ 5bb7bcc6a — adapted for MatterLite.
// Original: Copyright (C) 2020-2026 Denver Technologies, Inc.

//! Vim mode in the multi-line composers (M6 step 12b, MatterLite-ComposerVim.md): the Vim state
//! machine's events applied to the editor. Search (`/ ? * #`) and `:` are handed to the parent
//! as [`Event::Search`] and [`Event::ExCommand`]; `K` does nothing.

use ::vim::vim::{
    BracketChar, CharacterMotion, Direction, FindCharMotion, FirstNonWhitespaceMotion,
    InsertPosition, LineMotion, ModeTransition, MotionType, TextObjectInclusion, TextObjectType,
    VimHandler, VimMode, VimMotion, VimOperand, VimOperator, VimState, VimTextObject, WordBound,
    WordMotion, WordType,
};
use ::vim::{
    vim_a_block, vim_a_paragraph, vim_a_quote, vim_a_word, vim_inner_block, vim_inner_paragraph,
    vim_inner_quote, vim_inner_word, vim_word_iterator_from_offset,
};

use warpui::keymap::Keystroke;

use super::model::AnchorBias;
use super::*;
use crate::vim_registers::{RegisterContent, VimRegisters, VimSettings};

impl VimHandler for EditorView {
    fn insert_char(&mut self, c: char, ctx: &mut ViewContext<Self>) {
        self.user_insert(&c.to_string(), ctx);
    }

    fn keyword_prg(&mut self, _ctx: &mut ViewContext<Self>) {
        // `K`: nothing to look up in a chat message.
    }

    // Note that this event is intended for use in [`VimMode::Normal`]. Insertions should leave the
    // cursor _on_ the last char of the insertion, but [`EditorView::user_insert`] leaves the cursor
    // _after_ the last char. So, we have to call [`EditorModel::move_cursors_by_offset`] at
    // the end of this method.
    fn insert_text(
        &mut self,
        text: &str,
        position: &InsertPosition,
        count: u32,
        ctx: &mut ViewContext<Self>,
    ) {
        use InsertPosition as I;
        self.edit(
            ctx,
            Edits::new()
                .with_update_buffer(
                    PlainTextEditorViewAction::InsertChar,
                    EditOrigin::UserInitiated,
                    |editor_model, ctx| {
                        let text_to_repeat = match position {
                            I::LineAbove => text.to_owned() + "\n",
                            I::LineBelow => String::from("\n") + text,
                            _ => text.to_owned(),
                        };
                        editor_model.insert(
                            text_to_repeat.repeat(count as usize).as_str(),
                            None,
                            ctx,
                        );
                    },
                )
                .with_change_selections(|editor_model, ctx| {
                    match position {
                        I::AtCursor => {}
                        I::AfterCursor => editor_model.move_cursors_by_offset(
                            1,
                            &Direction::Forward,
                            /* keep_selection */ false,
                            /* stop_at_line_boundary */ false,
                            ctx,
                        ),
                        I::LineFirstNonWhitespace => {
                            editor_model.cursor_line_start_non_whitespace(false, ctx)
                        }
                        I::LineAbove => {
                            editor_model.cursor_line_start(/* keep_selection */ false, ctx)
                        }
                        I::LineEnd | I::LineBelow => {
                            editor_model.cursor_line_end(/* keep_selection */ false, ctx)
                        }
                    }
                })
                .with_post_buffer_edit_change_selections(|editor_model, ctx| {
                    editor_model.move_cursors_by_offset(
                        1,
                        &Direction::Backward,
                        /* keep_selection */ false,
                        /* stop_at_line_boundary */ false,
                        ctx,
                    );
                }),
        );
    }

    fn navigate_char(
        &mut self,
        character_count: u32,
        motion: &CharacterMotion,
        ctx: &mut ViewContext<Self>,
    ) {
        // The up-arrow history menu is unable to handle counts >1. Only emit "Up" and "Down"
        // events the parent view if the count is 1.
        // TODO: Update [`NavigationKey::Up`] and [`NavigationKey::Down`] to accept count.
        if *motion == CharacterMotion::Up
            && character_count == 1
            && self.vim_should_propagate_upward_navigation(ctx)
        {
            ctx.emit(Event::Navigate(NavigationKey::Up));
            return;
        }

        if *motion == CharacterMotion::Down
            && character_count == 1
            && self.vim_should_propagate_downward_navigation(ctx)
        {
            ctx.emit(Event::Navigate(NavigationKey::Down));
            return;
        }

        self.change_selections(ctx, |editor_model, ctx| {
            match motion {
                CharacterMotion::Left => {
                    editor_model.move_cursors_by_offset(
                        character_count,
                        &Direction::Backward,
                        /* keep_selection */ false,
                        /* stop_at_line_boundary */ true,
                        ctx,
                    )
                }
                CharacterMotion::Right => {
                    editor_model.move_cursors_by_offset(
                        character_count,
                        &Direction::Forward,
                        /* keep_selection */ false,
                        /* stop_at_line_boundary */ true,
                        ctx,
                    )
                }
                CharacterMotion::WrappingLeft => {
                    editor_model.move_cursor_ignoring_newlines(
                        character_count,
                        &Direction::Backward,
                        /* keep_selection */ false,
                        ctx,
                    )
                }
                CharacterMotion::WrappingRight => {
                    editor_model.move_cursor_ignoring_newlines(
                        character_count,
                        &Direction::Forward,
                        /* keep_selection */ false,
                        ctx,
                    )
                }
                CharacterMotion::Up => editor_model.move_up_by_offset(character_count, ctx),
                CharacterMotion::Down => editor_model.move_down_by_offset(character_count, ctx),
            }
        });
    }

    fn navigate_word(&mut self, word_count: u32, motion: &WordMotion, ctx: &mut ViewContext<Self>) {
        let WordMotion {
            direction,
            bound,
            word_type,
        } = motion;
        match direction {
            Direction::Forward => self.vim_cursor_forward_word(*bound, *word_type, word_count, ctx),
            Direction::Backward => {
                self.vim_cursor_backward_word(*bound, *word_type, word_count, ctx)
            }
        }
    }

    fn navigate_line(&mut self, line_count: u32, motion: &LineMotion, ctx: &mut ViewContext<Self>) {
        match motion {
            LineMotion::Start => self.move_to_line_start(ctx),
            LineMotion::FirstNonWhitespace => {
                self.change_selections(ctx, |editor_model, ctx| {
                    editor_model.cursor_line_start_non_whitespace(false, ctx);
                });
            }
            LineMotion::End => {
                // Only moving to the end of the line ($) uses number-repeat.
                self.change_selections(ctx, |editor_model, ctx| {
                    editor_model.move_down_by_offset(line_count.saturating_sub(1), ctx);
                    editor_model.cursor_line_end(false, ctx);
                });
            }
        }
    }

    fn first_nonwhitespace_motion(
        &mut self,
        count: u32,
        motion: &FirstNonWhitespaceMotion,
        ctx: &mut ViewContext<Self>,
    ) {
        self.change_selections(ctx, |editor_model, ctx| {
            match motion {
                FirstNonWhitespaceMotion::Up => editor_model.move_up_by_offset(count, ctx),
                FirstNonWhitespaceMotion::Down => editor_model.move_down_by_offset(count, ctx),
                FirstNonWhitespaceMotion::DownMinusOne => {
                    editor_model.move_down_by_offset(count - 1, ctx)
                }
            };
            editor_model.cursor_line_start_non_whitespace(false /* keep_selection */, ctx);
        });
    }

    fn find_char(
        &mut self,
        occurrence_count: u32,
        motion: &FindCharMotion,
        ctx: &mut ViewContext<Self>,
    ) {
        self.change_selections(ctx, |editor_model, ctx| {
            editor_model.vim_find_char(
                false, /* keep_selection */
                occurrence_count,
                motion,
                ctx,
            );
        });
    }

    fn navigate_paragraph(
        &mut self,
        count: u32,
        direction: &Direction,
        ctx: &mut ViewContext<Self>,
    ) {
        self.change_selections(ctx, |editor_model, ctx| {
            editor_model.vim_move_by_paragraph(count, direction, false, ctx);
        });
    }

    fn replace_char(
        &mut self,
        c: char,
        char_count: u32,
        advance: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        if advance {
            if self.distance_to_line_end(ctx) > 0 {
                self.replace_characters(c, 1, ctx);
                self.move_right(true, ctx);
            } else {
                self.user_insert(&c.to_string(), ctx);
            }
        } else if char_count <= self.distance_to_line_end(ctx) {
            self.replace_characters(c, char_count, ctx);
        }
    }

    fn replace_text(
        &mut self,
        text: &str,
        count: u32,
        already_applied: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        let repeat_count = count.saturating_sub(u32::from(already_applied));
        for _ in 0..repeat_count {
            for c in text.chars() {
                if self.distance_to_line_end(ctx) > 0 {
                    self.replace_characters(c, 1, ctx);
                    self.move_right(true, ctx);
                } else {
                    self.user_insert(&c.to_string(), ctx);
                }
            }
        }
        if !text.is_empty() {
            self.move_left(true, ctx);
        }
    }

    fn operation(
        &mut self,
        operator: &VimOperator,
        operand_count: u32,
        operand: &VimOperand,
        register_name: char,
        replacement_text: &str,
        ctx: &mut ViewContext<Self>,
    ) {
        // Selection logic is almost the same for all operators, so capture that in a closure first.
        let selection_change =
            |editor_model: &mut EditorModel, ctx: &mut ModelContext<EditorModel>| {
                match operand {
                    VimOperand::Motion {
                        motion,
                        motion_type,
                    } => {
                        match motion {
                            VimMotion::Character(motion) => {
                                editor_model.vim_select_for_char_motion(
                                    motion,
                                    motion_type,
                                    operator,
                                    operand_count,
                                    ctx,
                                );
                            }
                            VimMotion::Word(motion) => {
                                editor_model.vim_select_words(motion, operand_count, ctx);
                            }
                            VimMotion::Line(motion) => {
                                editor_model.vim_select_for_line_motion(motion, operand_count, ctx);
                            }
                            VimMotion::FirstNonWhitespace(motion) => {
                                editor_model.vim_select_for_first_nonwhitespace_motion(
                                    motion,
                                    motion_type,
                                    operator,
                                    operand_count,
                                    ctx,
                                );
                            }
                            VimMotion::FindChar(motion) => {
                                editor_model.vim_find_char(
                                    /* keep_selection */ true,
                                    operand_count,
                                    motion,
                                    ctx,
                                );
                            }
                            VimMotion::JumpToMatchingBracket => {
                                editor_model.vim_select_for_matching_bracket(ctx);
                            }
                            VimMotion::JumpToUnmatchedBracket(bracket) => {
                                editor_model.vim_move_cursor_to_unmatched_bracket(
                                    bracket, /* keep_selection */ true, ctx,
                                );
                            }
                            VimMotion::Paragraph(direction) => {
                                editor_model.vim_move_by_paragraph(
                                    operand_count,
                                    direction,
                                    /* keep_selection */ true,
                                    ctx,
                                );

                                if *motion_type == MotionType::Linewise {
                                    let include_newline = operator.includes_trailing_newline();
                                    editor_model.extend_selection_linewise(include_newline, ctx);
                                }
                            }
                            VimMotion::JumpToLastLine => {
                                editor_model
                                    .move_to_buffer_end(/* keep_selection */ true, ctx);
                                if *motion_type == MotionType::Linewise {
                                    let include_newline = operator.includes_trailing_newline();
                                    editor_model.extend_selection_linewise(include_newline, ctx);
                                }
                            }
                            VimMotion::JumpToFirstLine => {
                                let mut new_selections = editor_model.selections(ctx).clone();
                                for selection in new_selections.iter_mut() {
                                    selection.set_start(Anchor::Start);
                                }
                                editor_model.change_selections(new_selections, ctx);

                                if *motion_type == MotionType::Linewise {
                                    let include_newline = operator.includes_trailing_newline();
                                    editor_model.extend_selection_linewise(include_newline, ctx);
                                }
                            }
                            VimMotion::JumpToLine(line_number) => {
                                let max_row = editor_model.buffer(ctx).max_point().row;
                                let row = (*line_number).saturating_sub(1).min(max_row);
                                editor_model.move_cursor(
                                    /* keep_selection */ true,
                                    move |_, _| Point::new(row, 0),
                                    ctx,
                                );
                                if *motion_type == MotionType::Linewise {
                                    let include_newline = operator.includes_trailing_newline();
                                    editor_model.extend_selection_linewise(include_newline, ctx);
                                }
                            }
                        }
                    }
                    VimOperand::Line => {
                        let include_newline = operator.includes_trailing_newline();
                        editor_model.extend_selection_below(operand_count.saturating_sub(1), ctx);
                        editor_model.extend_selection_linewise(include_newline, ctx);
                    }
                    VimOperand::TextObject(VimTextObject {
                        inclusion,
                        object_type,
                    }) => {
                        editor_model.vim_select_text_object(object_type, *inclusion, operator, ctx);
                    }
                }
            };

        let motion_type = match operand {
            VimOperand::Motion { motion_type, .. } => *motion_type,
            VimOperand::TextObject(text_object) => match text_object {
                VimTextObject {
                    object_type: TextObjectType::Paragraph,
                    ..
                } => MotionType::Linewise,
                _ => MotionType::Charwise,
            },
            VimOperand::Line => MotionType::Linewise,
        };

        // Depending on the operator, we may or may not want a new Edit on the UndoStack.
        match operator {
            VimOperator::Delete | VimOperator::Change => {
                self.edit(
                    ctx,
                    Edits::new()
                        .with_update_buffer(
                            PlainTextEditorViewAction::Delete,
                            EditOrigin::UserInitiated,
                            |editor_model, ctx| {
                                editor_model.insert(replacement_text, None, ctx);
                            },
                        )
                        .with_change_selections(selection_change)
                        .with_before_buffer_edit(|editor_model, ctx| {
                            editor_model.copy_selection_to_vim_register(
                                register_name,
                                motion_type,
                                ctx,
                            );
                        })
                        .with_post_buffer_edit_change_selections(|editor_model, ctx| {
                            if motion_type == MotionType::Linewise {
                                editor_model.cursor_line_start(false, ctx);
                            }
                        }),
                );
            }
            VimOperator::ToggleCase | VimOperator::Lowercase | VimOperator::Uppercase => {
                self.edit(
                    ctx,
                    Edits::new()
                        .with_update_buffer(
                            PlainTextEditorViewAction::Delete,
                            EditOrigin::UserInitiated,
                            |editor_model, ctx| {
                                if operator == &VimOperator::ToggleCase {
                                    editor_model.toggle_selection_case(ctx);
                                } else if operator == &VimOperator::Lowercase {
                                    editor_model.selection_to_lowercase(ctx);
                                } else if operator == &VimOperator::Uppercase {
                                    editor_model.selection_to_uppercase(ctx);
                                }
                            },
                        )
                        .with_change_selections(selection_change),
                );
            }
            VimOperator::Yank => {
                self.change_selections(ctx, |editor_model, ctx| {
                    let existing_selections = editor_model.selections(ctx).clone();
                    selection_change(editor_model, ctx);
                    editor_model.copy_selection_to_vim_register(register_name, motion_type, ctx);
                    // Linewise motions don't alter the cursor position after the yank, but
                    // charwise motions do.
                    if motion_type == MotionType::Linewise {
                        // Reset the selections to what they were before the yank.
                        editor_model.change_selections(existing_selections, ctx);
                    } else {
                        editor_model.deselect(ctx);
                    }
                });
            }
            VimOperator::ToggleComment => {
                // Commenting is not enabled for the EditorView.
            }
            VimOperator::Indent | VimOperator::Dedent => {}
        }
    }

    fn change_mode(&mut self, old: &VimMode, new: &ModeTransition, ctx: &mut ViewContext<Self>) {
        match new.mode {
            VimMode::Normal => {
                if *old == VimMode::Insert {
                    // when exiting insert mode, move cursor back to cover
                    // the character that was last inserted.
                    self.move_left(/* stop at line start */ true, ctx);
                }
                self.vim_maybe_enforce_cursor_line_cap(ctx);
            }
            VimMode::Insert => self.vim_apply_insert_position(&new.position, ctx),
            VimMode::Visual(_) => self.vim_set_visual_tail(ctx),
            _ => {}
        }
        ctx.notify();
    }

    fn toggle_case(&mut self, char_count: u32, ctx: &mut ViewContext<Self>) {
        let chars_to_toggle = u32::min(char_count, self.distance_to_line_end(ctx));
        self.toggle_character_case(chars_to_toggle, ctx);
    }

    fn search(&mut self, direction: &Direction, ctx: &mut ViewContext<Self>) {
        ctx.emit(Event::Search {
            direction: *direction,
            term: None,
        });
    }

    fn cycle_search(&mut self, _direction: &Direction, _ctx: &mut ViewContext<Self>) {
        // Using "n" and "N" to navigate search is currently not supported for the generic editor view
    }

    /// The "*" and "#" commands are only supported when there is a single cursor.
    fn search_word_at_cursor(&mut self, direction: &Direction, ctx: &mut ViewContext<Self>) {
        let Some(point) = self.single_cursor_to_point(ctx) else {
            return;
        };
        let term = self
            .editor_model
            .as_ref(ctx)
            .buffer(ctx)
            .get_word_nearest_to_point(&point);

        ctx.emit(Event::Search {
            direction: *direction,
            term,
        });
    }

    fn ex_command(&mut self, ctx: &mut ViewContext<Self>) {
        ctx.emit(Event::ExCommand);
    }

    fn jump_to_first_line(&mut self, ctx: &mut ViewContext<Self>) {
        self.cursor_top(ctx);
    }

    fn jump_to_last_line(&mut self, ctx: &mut ViewContext<Self>) {
        self.change_selections(ctx, |editor_model, ctx| {
            editor_model.move_to_buffer_end(false /* keep_selection */, ctx);
            editor_model.cursor_line_start(false /* keep_selection */, ctx);
        });
    }

    fn jump_to_line(&mut self, line_number: u32, ctx: &mut ViewContext<Self>) {
        self.change_selections(ctx, |editor_model, ctx| {
            let max_row = editor_model.buffer(ctx).max_point().row;
            let row = line_number.saturating_sub(1).min(max_row);
            let point = Point::new(row, 0);
            editor_model.reset_selections_to_point(&point, ctx);
        });
    }

    fn jump_to_matching_bracket(&mut self, ctx: &mut ViewContext<Self>) {
        self.change_selections(ctx, |editor_model, ctx| {
            editor_model.vim_move_cursor_to_matching_bracket(/* keep_selection */ false, ctx);
        });
    }

    fn jump_to_unmatched_bracket(&mut self, bracket: &BracketChar, ctx: &mut ViewContext<Self>) {
        self.change_selections(ctx, |editor_model, ctx| {
            editor_model.vim_move_cursor_to_unmatched_bracket(
                bracket, /* keep_selection */ false, ctx,
            );
        });
    }

    fn paste(
        &mut self,
        count: u32,
        direction: &Direction,
        register_name: char,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(RegisterContent { text, motion_type }) = VimRegisters::handle(ctx)
            .update(ctx, |registers, ctx| {
                registers.read_from_register(register_name, ctx)
            })
        else {
            return;
        };
        match motion_type {
            MotionType::Charwise => {
                self.edit(
                    ctx,
                    Edits::new()
                        .with_update_buffer(
                            PlainTextEditorViewAction::Paste,
                            EditOrigin::UserInitiated,
                            |editor_model, ctx| {
                                for _ in 0..count {
                                    editor_model.insert(&text, None, ctx);
                                }
                            },
                        )
                        .with_change_selections(|editor_model, ctx| {
                            if *direction == Direction::Forward {
                                editor_model.move_cursors_by_offset(
                                    1,
                                    &Direction::Forward,
                                    /* keep_selection */ false,
                                    /* stop_at_line_boundary */ false,
                                    ctx,
                                );
                            }
                        })
                        .with_post_buffer_edit_change_selections(|editor_model, ctx| {
                            editor_model.move_cursors_by_offset(
                                1,
                                &Direction::Backward,
                                /* keep_selection */ false,
                                /* stop_at_line_boundary */ false,
                                ctx,
                            );
                        }),
                );
            }
            MotionType::Linewise => {
                self.edit(
                    ctx,
                    Edits::new()
                        .with_update_buffer(
                            PlainTextEditorViewAction::Paste,
                            EditOrigin::UserInitiated,
                            |editor_model, ctx| {
                                let text_to_insert = match direction {
                                    Direction::Backward => text.clone(),
                                    Direction::Forward => {
                                        "\n".to_owned()
                                            + if text.ends_with('\n') {
                                                &text[..text.len() - 1]
                                            } else {
                                                &text
                                            }
                                    }
                                };
                                for _ in 0..count {
                                    editor_model.insert(&text_to_insert, None, ctx);
                                }
                            },
                        )
                        .with_change_selections(|editor_model, ctx| match direction {
                            Direction::Backward => {
                                editor_model.cursor_line_start(/* keep_selection */ false, ctx)
                            }
                            Direction::Forward => {
                                editor_model.cursor_line_end(/* keep_selection */ false, ctx)
                            }
                        })
                        .with_post_buffer_edit_change_selections(|editor_model, ctx| {
                            match direction {
                                Direction::Backward => {
                                    for _ in 0..(text.len() * (count as usize)) {
                                        editor_model.move_cursors_by_offset(
                                            1,
                                            &Direction::Backward,
                                            /* keep_selection */ false,
                                            /* stop_at_line_boundary */ false,
                                            ctx,
                                        );
                                    }
                                }
                                Direction::Forward => {
                                    editor_model.cursor_line_start_non_whitespace(
                                        /* keep_selection */ false, ctx,
                                    );
                                }
                            };
                        }),
                );
            }
        }
    }

    /// Join the current line with the following one(s).
    /// This is implemented by replacing newline characters with spaces.
    fn join_line(&mut self, mut line_count: u32, ctx: &mut ViewContext<Self>) {
        // 1J joins two lines, which is the same as 2J.
        if line_count == 1 {
            line_count = 2;
        }
        self.edit(
            ctx,
            Edits::new().with_update_buffer(
                PlainTextEditorViewAction::Delete,
                EditOrigin::UserInitiated,
                |editor_model, ctx| {
                    let buffer = editor_model.buffer(ctx);
                    let mut new_selections: Vec<LocalSelection> = vec![];
                    for selection in editor_model.selections(ctx).iter() {
                        let Ok(start_offset) = selection.start().to_char_offset(buffer) else {
                            continue;
                        };
                        let Ok(chars) = buffer.chars_at(start_offset) else {
                            continue;
                        };
                        chars
                            .enumerate()
                            .filter(|&(_, c)| c == '\n')
                            .take(line_count.saturating_sub(1) as usize)
                            .for_each(|(addtl_offset, _)| {
                                let Ok(start_anchor) =
                                    buffer.anchor_before(start_offset + addtl_offset)
                                else {
                                    return;
                                };
                                let Ok(end_anchor) =
                                    buffer.anchor_before(start_offset + addtl_offset + 1)
                                else {
                                    return;
                                };

                                new_selections.push(LocalSelection {
                                    selection: Selection {
                                        start: start_anchor,
                                        end: end_anchor,
                                        reversed: false,
                                    },
                                    clamp_direction: Default::default(),
                                    goal_start_column: None,
                                    goal_end_column: None,
                                })
                            });
                    }
                    if let Ok(new_selections) = Vec1::try_from_vec(new_selections) {
                        editor_model.change_selections(new_selections, ctx);
                        editor_model.insert(" ", None, ctx);
                        editor_model.move_cursors_by_offset(
                            1,
                            &Direction::Backward,
                            /* keep_selection */ false,
                            /* stop_at_line_boundary */ true,
                            ctx,
                        );
                        editor_model.change_selections(
                            vec1![editor_model.last_selection(ctx).clone()],
                            ctx,
                        );
                    }
                },
            ),
        );
    }

    fn undo(&mut self, ctx: &mut ViewContext<Self>) {
        self.undo(ctx);
    }

    fn visual_operator(
        &mut self,
        operator: &VimOperator,
        motion_type: MotionType,
        register_name: char,
        ctx: &mut ViewContext<Self>,
    ) {
        let selection_change =
            |editor_model: &mut EditorModel, ctx: &mut ModelContext<EditorModel>| {
                let include_newline = operator.includes_trailing_newline();
                editor_model.vim_visual_selection_range(motion_type, include_newline, ctx);
            };
        match operator {
            VimOperator::Delete | VimOperator::Change => {
                self.edit(
                    ctx,
                    Edits::new()
                        .with_update_buffer(
                            PlainTextEditorViewAction::Delete,
                            EditOrigin::UserInitiated,
                            |editor_model, ctx| {
                                editor_model.insert("", None, ctx);
                            },
                        )
                        .with_change_selections(selection_change)
                        .with_before_buffer_edit(|editor_model, ctx| {
                            editor_model.copy_selection_to_vim_register(
                                register_name,
                                motion_type,
                                ctx,
                            );
                        })
                        .with_post_buffer_edit_change_selections(|editor_model, ctx| {
                            if motion_type == MotionType::Linewise {
                                editor_model.cursor_line_start(false, ctx);
                            }
                        }),
                );
            }
            VimOperator::ToggleCase | VimOperator::Lowercase | VimOperator::Uppercase => {
                self.edit(
                    ctx,
                    Edits::new()
                        .with_update_buffer(
                            PlainTextEditorViewAction::InsertChar,
                            EditOrigin::UserInitiated,
                            |editor_model, ctx| {
                                if operator == &VimOperator::ToggleCase {
                                    editor_model.toggle_selection_case(ctx);
                                } else if operator == &VimOperator::Lowercase {
                                    editor_model.selection_to_lowercase(ctx);
                                } else if operator == &VimOperator::Uppercase {
                                    editor_model.selection_to_uppercase(ctx);
                                }
                            },
                        )
                        .with_change_selections(selection_change),
                );
            }
            VimOperator::Yank => {
                self.change_selections(ctx, |editor_model, ctx| {
                    selection_change(editor_model, ctx);
                    editor_model.copy_selection_to_vim_register(register_name, motion_type, ctx);
                    editor_model.deselect(ctx);
                });
            }
            VimOperator::ToggleComment => {
                // Commenting is not enabled for the EditorView.
            }
            VimOperator::Indent | VimOperator::Dedent => {}
        }
    }

    fn visual_paste(
        &mut self,
        motion_type: MotionType,
        read_register_name: char,
        write_register_name: char,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(RegisterContent {
            text,
            motion_type: yanked_motion_type,
        }) = VimRegisters::handle(ctx).update(ctx, |registers, ctx| {
            registers.read_from_register(read_register_name, ctx)
        })
        else {
            return;
        };
        self.edit(
            ctx,
            Edits::new()
                .with_update_buffer(
                    PlainTextEditorViewAction::Paste,
                    EditOrigin::UserInitiated,
                    |editor_model, ctx| {
                        editor_model.insert(&text, None, ctx);
                    },
                )
                .with_change_selections(
                    |editor_model: &mut EditorModel, ctx: &mut ModelContext<EditorModel>| {
                        let include_newline = motion_type == MotionType::Linewise
                            && yanked_motion_type == MotionType::Linewise;
                        editor_model.vim_visual_selection_range(motion_type, include_newline, ctx);
                    },
                )
                .with_before_buffer_edit(|editor_model, ctx| {
                    editor_model.copy_selection_to_vim_register(
                        write_register_name,
                        motion_type,
                        ctx,
                    );
                })
                .with_post_buffer_edit_change_selections(|editor_model, ctx| {
                    if motion_type == MotionType::Linewise {
                        editor_model.cursor_line_start(false, ctx);
                    }
                }),
        );
    }

    fn visual_text_object(&mut self, text_object: &VimTextObject, ctx: &mut ViewContext<Self>) {
        self.change_selections(ctx, |editor_model, ctx| {
            let buffer = editor_model.buffer(ctx);
            // Text objects in visual mode actually change the selection tail from what we had set when we first entered visual mode.
            // Once we figure out the bounds for the text object(s), store the new tails in this Vec.
            let mut visual_tails = vec![];
            let VimTextObject {
                inclusion,
                object_type,
            } = text_object;

            let mut new_selections = editor_model.selections(ctx).clone();
            for selection in new_selections.iter_mut() {
                let Ok(offset) = selection.head().to_char_offset(buffer) else {
                    continue;
                };
                let selection_range = match (object_type, inclusion) {
                    (TextObjectType::Word(word_type), TextObjectInclusion::Around) => {
                        vim_a_word(buffer, offset, *word_type)
                    }
                    (TextObjectType::Word(word_type), TextObjectInclusion::Inner) => {
                        vim_inner_word(buffer, offset, *word_type)
                    }
                    // `vim_a_paragraph` and `vim_inner_paragraph` do _not_ include the trailing
                    // newline. For other operators, we rely on [`Self::extend_selection_linewise`]
                    // to grow the range to include the newline, but we don't call that for visual
                    // mode expansion of text objects.
                    (TextObjectType::Paragraph, TextObjectInclusion::Around) => {
                        vim_a_paragraph(buffer, offset).map(|range| range.start..range.end + 1)
                    }
                    (TextObjectType::Paragraph, TextObjectInclusion::Inner) => {
                        vim_inner_paragraph(buffer, offset).map(|range| range.start..range.end + 1)
                    }
                    (TextObjectType::Quote(quote_type), TextObjectInclusion::Around) => {
                        vim_a_quote(buffer, offset, *quote_type)
                    }
                    (TextObjectType::Quote(quote_type), TextObjectInclusion::Inner) => {
                        vim_inner_quote(buffer, offset, *quote_type)
                    }
                    (TextObjectType::Block(bracket_type), TextObjectInclusion::Around) => {
                        vim_a_block(buffer, offset, *bracket_type)
                    }
                    (TextObjectType::Block(bracket_type), TextObjectInclusion::Inner) => {
                        vim_inner_block(buffer, offset, *bracket_type, false)
                    }
                };
                let Some(Range { start, mut end }) = selection_range else {
                    continue;
                };
                if end > start {
                    end -= 1;
                }
                let Ok(mut end_point) = buffer.point_for_offset(end) else {
                    continue;
                };
                // Cursor always snaps to column 0 on paragraph text objects.
                if let TextObjectType::Paragraph = text_object.object_type {
                    end_point.column = 0;
                }
                let Ok(new_head) = buffer.anchor_at(end_point, AnchorBias::Left) else {
                    continue;
                };
                let Ok(new_tail) = buffer.anchor_at(start, AnchorBias::Left) else {
                    continue;
                };
                selection.set_start(new_head.clone());
                selection.set_end(new_head);
                visual_tails.push(new_tail);
            }
            editor_model.change_selections(new_selections, ctx);
            editor_model.vim_set_visual_tails(visual_tails);
        });
    }

    fn backspace(&mut self, ctx: &mut ViewContext<Self>) {
        self.backspace(ctx);
    }

    fn delete_forward(&mut self, ctx: &mut ViewContext<Self>) {
        self.delete(ctx);
    }

    fn escape(&mut self, ctx: &mut ViewContext<Self>) {
        self.escape(ctx);
    }
}

impl EditorView {
    /// What a mode badge shows ("NORMAL", "VISUAL LINE 2", …): none when Vim mode is off, or in
    /// Insert mode with nothing pending.
    pub fn vim_status_label(&self, app: &AppContext) -> Option<String> {
        let state = self.vim_state(app)?;
        (state.mode != VimMode::Insert || !state.showcmd.is_empty())
            .then(|| crate::vim_registers::mode_label(state.mode, state.showcmd))
    }

    pub(super) fn vim_mode_enabled(&self, ctx: &AppContext) -> bool {
        self.supports_vim_mode && VimSettings::as_ref(ctx).vim_mode_enabled()
    }

    /// Alternate path to Self::user_insert for when Vim mode is enabled. Forwards character
    /// commands to the VimFSA for interpretation.
    pub(super) fn vim_user_insert(&mut self, text: &str, ctx: &mut ViewContext<Self>) {
        self.vim_model.update(ctx, |vim_model, ctx| {
            for c in text.chars() {
                vim_model.typed_character(c, ctx);
            }
        });
        ctx.emit(Event::VimStatusUpdate)
    }

    /// Similar to Self::vim_user_insert, but for keystrokes which aren't represented by a char.
    pub(super) fn vim_keystroke(&mut self, keystroke: &Keystroke, ctx: &mut ViewContext<Self>) {
        self.vim_model.update(ctx, |vim_model, ctx| {
            vim_model.keypress(keystroke, ctx);
        });
        ctx.emit(Event::VimStatusUpdate)
    }

    /// Clears the VimFSA's pending command state and enters insert mode.
    pub(super) fn vim_force_insert_mode(&mut self, ctx: &mut ViewContext<Self>) {
        self.vim_model.update(ctx, |vim, ctx| {
            vim.force_insert_mode(ctx);
        });
        // A parent's mode badge changes too.
        ctx.emit(Event::VimStatusUpdate);
    }

    /// Vim keybinding-specific function to determine if an upward motion (i.e. `k`)
    /// should be propagated to the parent View.
    ///
    /// When Vim keybindings are enabled,
    /// j/k navigation should be prioritize in-editor navigation.
    /// whereas arrow keys should propagate as usual.
    pub(super) fn vim_should_propagate_upward_navigation(
        &self,
        ctx: &mut ViewContext<Self>,
    ) -> bool {
        match self.propagate_vertical_navigation_keys {
            PropagateAndNoOpNavigationKeys::Never => false,
            PropagateAndNoOpNavigationKeys::Always | PropagateAndNoOpNavigationKeys::AtBoundary => {
                self.single_cursor_on_first_line(ctx)
            }
        }
    }

    /// Vim keybinding-specific function to determine if a downward motion (i.e. `j`)
    /// should be propagated to the parent View.
    ///
    /// When Vim keybindings are enabled,
    /// j/k navigation should be prioritize in-editor navigation.
    /// whereas arrow keys should propagate as usual.
    pub(super) fn vim_should_propagate_downward_navigation(
        &self,
        ctx: &mut ViewContext<Self>,
    ) -> bool {
        match self.propagate_vertical_navigation_keys {
            PropagateAndNoOpNavigationKeys::Never => false,
            PropagateAndNoOpNavigationKeys::Always | PropagateAndNoOpNavigationKeys::AtBoundary => {
                self.single_cursor_on_last_line(ctx)
            }
        }
    }

    /// When in Vim mode, specifically normal mode, the block cursor cannot go past the last
    /// character on the line as the beam cursor can. We call this "line capping." This helper
    /// method determines if line capping needs to be enforced, and if so, enforces it.
    ///
    /// TODO: ideally, this wouldn't be treated as a separate 'edit' from the 'edit' that was
    /// produced by the initial user-action.
    pub(super) fn vim_maybe_enforce_cursor_line_cap(&mut self, ctx: &mut ViewContext<Self>) {
        if let Some(VimMode::Normal) = self.vim_mode(ctx)
            && self.editor_model.as_ref(ctx).vim_needs_line_capping(ctx)
        {
            self.edit(
                ctx,
                Edits::new().with_change_selections(|model, ctx| {
                    model.vim_enforce_cursor_line_cap(ctx);
                }),
            );
        }
    }

    /// If vim keybindings are enabled, return the [`VimMode`]. Otherwise, return None.
    pub(super) fn vim_mode(&self, ctx: &AppContext) -> Option<VimMode> {
        self.vim_state(ctx).map(|state| state.mode)
    }

    /// If vim keybindings are enabled, return the [`VimState`]. Otherwise, return None.
    pub(super) fn vim_state<'a>(&self, ctx: &'a AppContext) -> Option<VimState<'a>> {
        self.vim_mode_enabled(ctx)
            .then(|| self.vim_model.as_ref(ctx).state())
    }

    /// Return whether the vim state has any pending commands or mode changes.
    pub(super) fn vim_has_pending(&self, ctx: &AppContext) -> bool {
        self.vim_state(ctx).is_some_and(|vim_state| {
            (vim_state.mode != VimMode::Normal) || (!vim_state.showcmd.is_empty())
        })
    }

    /// Send the 'escape' keystroke to the VimFSA.
    pub(super) fn vim_escape(&mut self, ctx: &mut ViewContext<Self>) {
        self.vim_keystroke(&Keystroke::parse("escape").expect("escape parses"), ctx)
    }

    fn vim_apply_insert_position(
        &mut self,
        position: &InsertPosition,
        ctx: &mut ViewContext<Self>,
    ) {
        match position {
            InsertPosition::AtCursor => {}
            InsertPosition::AfterCursor => {
                self.change_selections(ctx, |editor_model, ctx| {
                    editor_model.move_cursors_by_offset(
                        1,
                        &Direction::Forward,
                        /* keep_selection */ false,
                        /* stop_at_line_boundary */ true,
                        ctx,
                    );
                });
            }
            InsertPosition::LineFirstNonWhitespace => {
                self.change_selections(ctx, |editor_model, ctx| {
                    editor_model.cursor_line_start_non_whitespace(false, ctx);
                });
            }
            InsertPosition::LineEnd => self.change_selections(ctx, |editor_model, ctx| {
                editor_model.cursor_line_end(false, ctx);
            }),
            InsertPosition::LineAbove => self.newline_before(ctx),
            InsertPosition::LineBelow => self.newline_after(ctx),
        }
    }

    fn vim_set_visual_tail(&mut self, ctx: &mut ViewContext<Self>) {
        self.editor_model.update(ctx, |editor_model, ctx| {
            editor_model.vim_set_visual_tail_to_selection_heads(ctx);
        });
    }

    fn vim_cursor_forward_word(
        &mut self,
        bound: WordBound,
        word_type: WordType,
        word_count: u32,
        ctx: &mut ViewContext<Self>,
    ) {
        self.change_selections(ctx, |editor_model, ctx| {
            let buffer = editor_model.buffer(ctx);

            let mut new_selections = editor_model.selections(ctx).clone();
            for selection in new_selections.iter_mut() {
                let Ok(end_offset) = selection.end().to_char_offset(buffer) else {
                    continue;
                };

                let Ok(boundaries) = vim_word_iterator_from_offset(
                    end_offset,
                    buffer,
                    Direction::Forward,
                    bound,
                    word_type,
                ) else {
                    continue;
                };

                let cursor = buffer
                    .anchor_at(
                        boundaries
                            .take(word_count as usize)
                            .last()
                            .unwrap_or(end_offset),
                        AnchorBias::Right,
                    )
                    .unwrap_or_else(|_| selection.end().clone());

                selection.set_selection(Selection::single_cursor(cursor));
                selection.goal_start_column = None;
                selection.goal_end_column = None;
            }
            editor_model.change_selections(new_selections, ctx);
        });
    }

    fn vim_cursor_backward_word(
        &mut self,
        bound: WordBound,
        word_type: WordType,
        word_count: u32,
        ctx: &mut ViewContext<Self>,
    ) {
        self.change_selections(ctx, |editor_model, ctx| {
            let buffer = editor_model.buffer(ctx);
            let mut new_selections = editor_model.selections(ctx).clone();
            for selection in new_selections.iter_mut() {
                let Ok(end_offset) = selection.end().to_char_offset(buffer) else {
                    continue;
                };

                let Ok(boundaries) = vim_word_iterator_from_offset(
                    end_offset,
                    buffer,
                    Direction::Backward,
                    bound,
                    word_type,
                ) else {
                    continue;
                };

                let cursor = buffer
                    .anchor_at(
                        boundaries
                            .take(word_count as usize)
                            .last()
                            .unwrap_or(end_offset),
                        AnchorBias::Left,
                    )
                    .unwrap_or_else(|_| selection.end().clone());

                selection.set_selection(Selection::single_cursor(cursor));
                selection.goal_start_column = None;
                selection.goal_end_column = None;
            }
            editor_model.change_selections(new_selections, ctx);
        });
    }

    /// Get the number of characters between the current selection's endpoint and
    /// the end of the line.
    fn distance_to_line_end(&self, ctx: &mut ViewContext<Self>) -> u32 {
        let model = self.model().as_ref(ctx);
        let buffer = model.buffer(ctx);
        let current_position = model
            .last_selection(ctx)
            .to_offset(buffer)
            .end
            .to_point(buffer)
            .expect("Last selection's end must be a valid Point");
        let line_end = buffer.line_len(current_position.row).unwrap_or_default();
        line_end.saturating_sub(current_position.column)
    }

    /// Replace characters under the cursor with the given character `c`.
    fn replace_characters(&mut self, c: char, char_count: u32, ctx: &mut ViewContext<Self>) {
        let action = if c == ' ' {
            PlainTextEditorViewAction::Space
        } else {
            PlainTextEditorViewAction::InsertChar
        };

        self.edit(
            ctx,
            Edits::new()
                .with_update_buffer(action, EditOrigin::UserInitiated, |editor_model, ctx| {
                    editor_model.insert(&c.to_string().repeat(char_count as usize), None, ctx);
                })
                .with_change_selections(|editor_model, ctx| {
                    editor_model.move_cursors_by_offset(
                        char_count,
                        &Direction::Forward,
                        /* keep_selection */ true,
                        /* stop_at_line_boundary */ true,
                        ctx,
                    );
                })
                .with_post_buffer_edit_change_selections(|editor_model, ctx| {
                    editor_model.move_cursors_by_offset(
                        u32::min(1, char_count),
                        &Direction::Backward,
                        /* keep_selection */ false,
                        /* stop_at_line_boundary */ true,
                        ctx,
                    );
                }),
        );
    }

    /// Toggle case for characters under and after the cursor.
    fn toggle_character_case(&mut self, char_count: u32, ctx: &mut ViewContext<Self>) {
        self.edit(
            ctx,
            Edits::new()
                .with_update_buffer(
                    PlainTextEditorViewAction::InsertChar,
                    EditOrigin::UserInitiated,
                    |editor_model, ctx| {
                        editor_model.toggle_selection_case(ctx);
                    },
                )
                .with_change_selections(|editor_model, ctx| {
                    editor_model.move_cursors_by_offset(
                        char_count,
                        &Direction::Forward,
                        /* keep_selection */ true,
                        /* stop_at_line_boundary */ true,
                        ctx,
                    );
                }),
        );
    }

    fn newline_after(&mut self, ctx: &mut ViewContext<Self>) {
        self.edit(
            ctx,
            Edits::new()
                .with_update_buffer(
                    PlainTextEditorViewAction::InsertChar,
                    EditOrigin::UserInitiated,
                    |editor_model, ctx| editor_model.insert("\n", None, ctx),
                )
                .with_change_selections(|editor_model, ctx| {
                    editor_model.cursor_line_end(/* keep_selection */ false, ctx);
                }),
        );
    }

    fn newline_before(&mut self, ctx: &mut ViewContext<Self>) {
        self.edit(
            ctx,
            Edits::new()
                .with_update_buffer(
                    PlainTextEditorViewAction::InsertChar,
                    EditOrigin::UserInitiated,
                    |editor_model, ctx| editor_model.insert("\n", None, ctx),
                )
                .with_change_selections(|editor_model, ctx| {
                    editor_model.cursor_line_start(/* keep_selection */ false, ctx);
                })
                .with_post_buffer_edit_change_selections(|editor_model, ctx| {
                    editor_model.move_cursors_by_offset(
                        1,
                        &Direction::Backward,
                        false, /* keep_selection */
                        /* stop_at_line_boundary */ false,
                        ctx,
                    );
                }),
        );
    }
}
