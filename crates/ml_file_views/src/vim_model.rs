// SPDX-License-Identifier: AGPL-3.0-only
// Derived from warp-terminal `app/src/code/editor/model.rs` (the Vim operations of
// `CodeEditorModel`) and `app/src/util/link_detection.rs` (`get_word_range_at_offset`)
// @ 5bb7bcc6a — adapted for MatterLite.
// Original: Copyright (C) 2020-2026 Denver Technologies, Inc.

//! What Vim commands do to a [`FileViewModel`]'s text and cursors (M6 step 12): motions,
//! operator selections, text objects, visual-mode ranges, replace, case changes and smart
//! indent for `o`, `O` and `cc`. `crate::vim_handler` maps the Vim state machine's events
//! onto these.

use std::ops::Range;
use std::{cmp, mem};

use itertools::Itertools;
use num_traits::SaturatingSub;
use string_offset::CharOffset;
use vec1::{Vec1, vec1};
use vim::vim::{
    BracketChar, CharacterMotion, Direction, FindCharMotion, FirstNonWhitespaceMotion,
    InsertPosition, LineMotion, MotionType, TextObjectInclusion, TextObjectType, VimOperator,
    VimTextObject, WordBound, WordMotion, WordType,
};
use vim::{
    find_next_paragraph_end, find_previous_paragraph_start, vim_a_block, vim_a_paragraph,
    vim_a_quote, vim_a_word, vim_find_char_on_line, vim_find_matching_bracket, vim_inner_block,
    vim_inner_paragraph, vim_inner_quote, vim_inner_word, vim_word_iterator_from_offset,
};
use warp_editor::content::buffer::{
    AutoScrollBehavior, Buffer, BufferEditAction, BufferSelectAction, EditOrigin, SelectionOffsets,
    ToBufferCharOffset, ToBufferPoint, VimInsertPoint,
};
use warp_editor::model::CoreEditorModel;
use warp_editor::render::model::{AutoScrollMode, ColumnUnit};
use warp_editor::selection::TextDirection;
use warpui::text::TextBuffer;
use warpui::text::point::Point;
use warpui::text::word_boundaries::WordBoundariesPolicy;
use warpui::units::IntoPixels;
use warpui::{AppContext, ModelContext};

use super::FileViewModel;

/// Enum used for vim movements to the start and end of lines
pub enum LineBound {
    Start,
    End,
}

enum IndentMode {
    NewlineAbove,
    NewlineBelow,
    LinewiseChange,
}

struct IndentResult {
    /// The indentation to insert before the cursor
    insert_before_cursor: String,
}

/// Case transformation kinds used by vim toggle case.
pub enum CaseTransform {
    Toggle,
    Uppercase,
    Lowercase,
}

impl CaseTransform {
    fn apply_to(&self, input: String) -> String {
        match self {
            CaseTransform::Toggle => input
                .chars()
                .map(|c| {
                    if c.is_lowercase() {
                        c.to_uppercase().next().unwrap_or(c)
                    } else if c.is_uppercase() {
                        c.to_lowercase().next().unwrap_or(c)
                    } else {
                        c
                    }
                })
                .collect(),
            CaseTransform::Uppercase => input.to_uppercase(),
            CaseTransform::Lowercase => input.to_lowercase(),
        }
    }
}

impl FileViewModel {
    /// Helper fn to set selections easily for vim features
    pub fn vim_set_selections(
        &mut self,
        selections: Vec1<SelectionOffsets>,
        autoscroll: AutoScrollBehavior,
        ctx: &mut ModelContext<Self>,
    ) {
        self.selection.update(ctx, |selection, ctx| {
            selection.update_selection(
                BufferSelectAction::SetSelectionOffsets { selections },
                autoscroll,
                ctx,
            );
        });
    }

    /// Set selections but save goal columns.
    /// update_selection typically overwrites goal columns; this fn will save and restore them.
    pub fn vim_set_selections_preserving_goal_xs(
        &mut self,
        selections: Vec1<SelectionOffsets>,
        autoscroll: AutoScrollBehavior,
        ctx: &mut ModelContext<Self>,
    ) {
        self.selection.update(ctx, |selection, ctx| {
            let saved_goal_xs = selection.goal_xs.clone();
            selection.update_selection(
                BufferSelectAction::SetSelectionOffsets { selections },
                autoscroll,
                ctx,
            );
            selection.goal_xs = saved_goal_xs;
        });
    }

    /// Returns the word under or immediately after the primary cursor on the current line,
    /// if one exists. The search does not cross line boundaries.
    /// This is used to populate the find bar for vim's `search_word_at_cursor` (`*` and `#`)
    pub fn word_under_cursor_for_search(&self, app: &AppContext) -> Option<String> {
        let buffer = self.content().as_ref(app);
        let selections = self.selections(app);
        let selection = *selections.first();
        let cursor_offset = selection.head;

        get_word_range_at_offset(buffer, cursor_offset, None)
            .map(|range| buffer.text_in_range(range).into_string())
    }

    pub fn jump_to_line_column(
        &self,
        line: usize,
        column: Option<usize>,
        ctx: &mut ModelContext<Self>,
    ) {
        let buffer = self.content().as_ref(ctx);

        // If column number is not provided, we should place the cursor before the first non-tab stop character in the line.
        let col_num = match column {
            Some(idx) => idx,
            None => {
                let offset = Point::new(line as u32, 0).to_buffer_char_offset(buffer);
                buffer
                    .indented_line_delta(offset)
                    .unwrap_or(CharOffset::zero())
                    .as_usize()
            }
        };

        let offset = Point::new(line as u32, col_num as u32).to_buffer_char_offset(buffer);

        self.selection_model().update(ctx, |selection, ctx| {
            selection.update_selection(
                BufferSelectAction::AddCursorAt {
                    offset,
                    clear_selections: true,
                },
                AutoScrollBehavior::Override(AutoScrollMode::PositionOffsetInViewportCenter(
                    offset,
                )),
                ctx,
            )
        });
        self.validate(ctx)
    }

    /// Approximate the number of lines in the current viewport with viewport_height / base_line_height.
    pub fn lines_in_viewport(&self, ctx: &AppContext) -> usize {
        let render_state = self.render_state().as_ref(ctx);
        let viewport_height = render_state.viewport().height();
        let line_height = render_state.styles().base_line_height();

        (viewport_height.as_f32() / line_height.as_f32()).ceil() as usize
    }

    pub fn line_height(&self, ctx: &AppContext) -> f32 {
        let render_state = self.render_state().as_ref(ctx);
        render_state.styles().base_line_height().as_f32()
    }

    /// Set Vim visual tails to the current selection heads (cursor positions).
    pub fn vim_set_visual_tail_to_selection_heads(&mut self, ctx: &mut ModelContext<Self>) {
        let selection_model = self.buffer_selection.as_ref(ctx);
        let selections = selection_model.selection_offsets();
        self.vim_visual_tails = selections.iter().map(|s| s.head).collect();
    }

    pub fn vim_visual_tails(&self) -> &Vec<CharOffset> {
        &self.vim_visual_tails
    }

    /// Return the ranges represented by the current Vim visual tails and
    /// selection heads without consuming the tails.
    pub fn vim_visual_selection_ranges(
        &self,
        motion_type: MotionType,
        ctx: &AppContext,
    ) -> Vec<Range<CharOffset>> {
        let selection_model = self.buffer_selection.as_ref(ctx);
        let buffer = self.content().as_ref(ctx);

        selection_model
            .selection_offsets()
            .iter()
            .zip(self.vim_visual_tails.iter())
            .map(|(selection, visual_tail)| {
                let mut start = *visual_tail;
                let mut end = selection.head;
                if start > end {
                    mem::swap(&mut start, &mut end);
                }

                let max_offset = buffer.max_charoffset();
                if end < max_offset
                    && (motion_type != MotionType::Linewise
                        || buffer.char_at(end).is_some_and(|c| c != '\n'))
                {
                    end += 1;
                }

                if motion_type == MotionType::Linewise {
                    let start_point = start.to_buffer_point(buffer);
                    start = Point::new(start_point.row, 0).to_buffer_char_offset(buffer);

                    let end_point = end.to_buffer_point(buffer);
                    if end_point.column != 0 {
                        end = Point::new(end_point.row, buffer.line_len(end_point.row))
                            .to_buffer_char_offset(buffer);
                    }
                }

                start..end
            })
            .collect()
    }

    /// Expand the current selection(s) for a visual-mode operation using stored visual tails.
    /// Charwise visual mode includes the character under the block cursor; linewise visual mode
    /// expands to the full line bounds.
    ///
    /// This is used by operators to get the actual selection range for visual operations.
    pub fn vim_visual_selection_range(
        &mut self,
        motion_type: MotionType,
        include_newline: bool,
        ctx: &mut ModelContext<Self>,
    ) {
        let selection_model = self.buffer_selection.as_ref(ctx);
        let buffer = self.content().as_ref(ctx);
        let vim_visual_tails = mem::take(&mut self.vim_visual_tails);

        let new_selections = selection_model
            .selection_offsets()
            .iter()
            .zip(vim_visual_tails.iter())
            .map(|(selection, visual_tail)| {
                let mut start = *visual_tail;
                let mut end = selection.head;
                if start > end {
                    mem::swap(&mut start, &mut end);
                }

                let max_offset = buffer.max_charoffset();
                // Include the char under the block cursor for charwise/visual.
                // For linewise, only include +1 if it won't move onto the next line (i.e., the
                // current char at `end` is not a newline).
                if end < max_offset
                    && (motion_type != MotionType::Linewise
                        || buffer.char_at(end).map(|c| c != '\n').unwrap_or(false))
                {
                    end += 1;
                }

                if motion_type == MotionType::Linewise {
                    let point = start.to_buffer_point(buffer);

                    let start_point = Point::new(point.row, 0);
                    let end_point = end.to_buffer_point(buffer);
                    let new_end = if end_point.column == 0 {
                        end_point
                    } else {
                        Point::new(end_point.row, buffer.line_len(end_point.row))
                    };

                    start = start_point.to_buffer_char_offset(buffer);
                    end = new_end.to_buffer_char_offset(buffer);

                    if include_newline {
                        let start_newline = start.as_usize() > 0
                            && buffer
                                .char_at(start.saturating_sub(&1.into()))
                                .map(|c| c == '\n')
                                .unwrap_or(false);
                        let end_newline = buffer.char_at(end).map(|c| c == '\n').unwrap_or(false);

                        if end_newline && end < max_offset {
                            end += 1;
                        } else if start_newline {
                            start = start.saturating_sub(&1.into());
                        }
                    }
                }

                SelectionOffsets {
                    head: start,
                    tail: end,
                }
            })
            .collect_vec();

        if let Ok(new_selections) = Vec1::try_from_vec(new_selections) {
            self.vim_set_selections_preserving_goal_xs(
                new_selections,
                AutoScrollBehavior::Selection,
                ctx,
            );
        }
    }

    pub fn toggle_comments(&mut self, ctx: &mut ModelContext<Self>) {
        let Some(prefix) = self.syntax_tree.as_ref(ctx).comment_prefix() else {
            return;
        };

        let buffer = self.content().as_ref(ctx);
        let selection_model = self.buffer_selection.as_ref(ctx);
        let lines = selection_model.selected_lines(ctx);
        let all_selected_lines_commented = lines
            .iter()
            .all(|line| buffer.line_decorated_with_prefix(*line, prefix));

        // When we are adding comments, typically editors add an additional whitespace between prefix
        // and the original content of the line.
        let prefix = if !all_selected_lines_commented {
            format!("{prefix} ")
        } else {
            prefix.to_string()
        };

        let selection_model = self.buffer_selection.clone();
        self.update_content(
            |mut content, ctx| {
                content.apply_edit(
                    BufferEditAction::TogglePrefixForLines {
                        lines,
                        prefix: &prefix,
                        remove: all_selected_lines_commented,
                    },
                    EditOrigin::UserInitiated,
                    selection_model,
                    ctx,
                );
            },
            ctx,
        );
        self.validate(ctx)
    }

    /// Whether the given range is wrapped in the supported bracket pairs of the active language.
    pub fn range_wrapped_in_bracket(&self, range: Range<CharOffset>, ctx: &AppContext) -> bool {
        let Some(bracket_pairs) = self.syntax_tree.as_ref(ctx).bracket_pairs() else {
            return false;
        };

        let buffer = self.content.as_ref(ctx);

        // Early return if the range is at the start of buffer.
        if range.start == CharOffset::zero() {
            return false;
        }

        let Some(opening_char) = buffer.char_at(range.start - 1) else {
            return false;
        };

        let Some(ending_char) = buffer.char_at(range.end) else {
            return false;
        };

        bracket_pairs
            .iter()
            .any(|(start, end)| *start == opening_char && *end == ending_char)
    }

    /// Replace char_count characters starting at the cursor, used by vim
    pub fn replace_char(&mut self, c: char, char_count: u32, ctx: &mut ModelContext<Self>) {
        let buffer = self.content().as_ref(ctx);
        let selection_model = self.buffer_selection.as_ref(ctx);
        let selections = selection_model.selection_offsets();
        let mut edits = Vec::new();
        let mut new_selections_vec = Vec::with_capacity(selections.len());

        for selection in selections.iter() {
            let start = selection.head;
            let line_end = buffer
                .containing_line_end(start)
                .saturating_sub(&CharOffset::from(1));

            // Don't make edits if we don't have space for the entire replacement on the line.
            let remaining = line_end - start;
            if remaining.as_usize() < char_count as usize {
                // No replacement; keep cursor as-is
                new_selections_vec.push(SelectionOffsets {
                    head: selection.head,
                    tail: selection.tail,
                });
                continue;
            }

            let replacement = c.to_string().repeat(char_count as usize);
            let end = start + CharOffset::from(char_count as usize);
            edits.push((replacement, start..end));
            // After replacement, place cursor on the last replaced character (end - 1)
            let new_pos = end.saturating_sub(&CharOffset::from(1));
            new_selections_vec.push(SelectionOffsets {
                head: new_pos,
                tail: new_pos,
            });
        }

        if let Ok(edits) = Vec1::try_from_vec(edits) {
            let selection_model = self.buffer_selection.clone();
            self.update_content(
                |mut content, ctx| {
                    content.apply_edit(
                        BufferEditAction::InsertAtCharOffsetRanges { edits: &edits },
                        EditOrigin::UserInitiated,
                        selection_model,
                        ctx,
                    );
                },
                ctx,
            );
            // Update selections to the computed positions
            if let Ok(new_selections) = vec1::Vec1::try_from_vec(new_selections_vec) {
                self.vim_set_selections(new_selections, AutoScrollBehavior::Selection, ctx);
            }
        }
    }

    /// Replace text from each cursor through the current line, inserting any
    /// remainder once the cursor reaches EOL. The resulting cursors sit after
    /// the replacement text, matching the live cursor position in Vim's `R` mode.
    pub fn vim_replace_text(&mut self, text: &str, ctx: &mut ModelContext<Self>) {
        let text_len = CharOffset::from(text.chars().count());
        if text_len == CharOffset::zero() {
            return;
        }

        let buffer = self.content().as_ref(ctx);
        let selections = self.buffer_selection.as_ref(ctx).selection_offsets();
        let mut edits = Vec::with_capacity(selections.len());
        let mut new_selections = Vec::with_capacity(selections.len());
        for selection in selections.iter() {
            let start = selection.head;
            let line_content_end = buffer
                .containing_line_end(start)
                .saturating_sub(&CharOffset::from(1));
            let replace_len = (line_content_end - start).min(text_len);
            edits.push((text.to_owned(), start..start + replace_len));
            let new_pos = start + text_len;
            new_selections.push(SelectionOffsets {
                head: new_pos,
                tail: new_pos,
            });
        }

        let Ok(edits) = Vec1::try_from_vec(edits) else {
            return;
        };
        let selection_model = self.buffer_selection.clone();
        self.update_content(
            |mut content, ctx| {
                content.apply_edit(
                    BufferEditAction::InsertAtCharOffsetRanges { edits: &edits },
                    EditOrigin::UserInitiated,
                    selection_model,
                    ctx,
                );
            },
            ctx,
        );
        if let Ok(new_selections) = Vec1::try_from_vec(new_selections) {
            self.vim_set_selections(new_selections, AutoScrollBehavior::Selection, ctx);
        }
    }

    /// Clear any selections, leaving the cursor at the start of the selection.
    /// This is used for vim-style deselection where the cursor should end up at
    /// the beginning of what was selected (e.g., after yank operations).
    pub fn vim_clear_selections(&mut self, ctx: &mut ModelContext<Self>) {
        self.selection.update(ctx, |selection, ctx| {
            let first_selection = *selection.selections(ctx).first();
            selection.update_selection(
                BufferSelectAction::SetSelectionOffsets {
                    selections: vec1![SelectionOffsets {
                        head: first_selection.head,
                        tail: first_selection.head,
                    }],
                },
                AutoScrollBehavior::None,
                ctx,
            );
        })
    }

    /// Returns true iff any selection is past the last character in the line.
    /// In Vim mode, this scenario needs to be corrected (see [`Self::vim_enforce_cursor_line_cap`]).
    pub fn vim_needs_line_capping(&self, ctx: &AppContext) -> bool {
        let buffer = self.content().as_ref(ctx);
        let selection_model = self.buffer_selection.as_ref(ctx);

        // Only consider capping when we're using block cursors (i.e., all selections are cursors).
        // Otherwise, if a user clicks-and-drags to select a range of text with vim mode enabled, they
        // might not be able to select the last char in a line.
        if !selection_model.all_single_cursors() {
            return false;
        }

        let selections = selection_model.selection_offsets();

        selections.iter().any(|selection| {
            let head_point = selection.head.to_buffer_point(buffer);
            let line_len = buffer.line_len(head_point.row);
            line_len > 0 && head_point.column >= line_len
        })
    }

    /// If the cursor is after the last character in the line, move it back
    /// so that it's covering the last character in the line instead.
    pub fn vim_enforce_cursor_line_cap(&mut self, ctx: &mut ModelContext<Self>) {
        let buffer = self.content().as_ref(ctx);
        let selection_model = self.buffer_selection.as_ref(ctx);
        let current_selections = selection_model.selection_offsets();

        let new_selections = current_selections.mapped(|selection| {
            let head_point = selection.head.to_buffer_point(buffer);
            let tail_point = selection.tail.to_buffer_point(buffer);

            // Compute line lengths for the head and tail rows independently so we don't
            // incorrectly clamp one end of a multi-line selection using the other's row length.
            let head_line_len = buffer.line_len(head_point.row);
            let tail_line_len = buffer.line_len(tail_point.row);

            let mut new_head = selection.head;
            let mut new_tail = selection.tail;

            if head_line_len > 0 && head_point.column >= head_line_len {
                new_head = selection.head.saturating_sub(&CharOffset::from(1));
            }
            if tail_line_len > 0 && tail_point.column >= tail_line_len {
                new_tail = selection.tail.saturating_sub(&CharOffset::from(1));
            }

            SelectionOffsets {
                head: new_head,
                tail: new_tail,
            }
        });

        self.vim_set_selections_preserving_goal_xs(new_selections, AutoScrollBehavior::None, ctx);
    }

    /// Horizontal cursor movement for vim in the code editor.
    /// Separate from the model's `move_left` and `move_right` functions to allow for stopping at
    /// line boundaries and vim-specific selection logic.
    pub fn vim_move_horizontal_by_offset(
        &mut self,
        char_count: u32,
        direction: &Direction,
        keep_selection: bool,
        stop_at_line_boundary: bool,
        ctx: &mut ModelContext<Self>,
    ) {
        let buffer = self.content().as_ref(ctx);
        let selection_model = self.buffer_selection.as_ref(ctx);
        let current_selections = selection_model.selection_offsets();

        let new_selections = current_selections.mapped(|selection| {
            let mut head = selection.head;

            if stop_at_line_boundary {
                // For repeat motions that should not cross line boundaries, bound the movement within the line.
                let head_point = head.to_buffer_point(buffer);
                let offset_change = match direction {
                    Direction::Backward => u32::min(head_point.column, char_count),
                    Direction::Forward => {
                        let line_len = buffer.line_len(head_point.row);
                        u32::min(line_len.saturating_sub(head_point.column), char_count)
                    }
                };

                head = match direction {
                    Direction::Backward => {
                        head.saturating_sub(&CharOffset::from(offset_change as usize))
                    }
                    Direction::Forward => {
                        let max_offset = buffer.max_charoffset();
                        cmp::min(max_offset, head + offset_change as usize)
                    }
                };
            } else {
                // Wrapping behavior: step using CharOffsets only and skip over newline characters
                let max_offset = buffer.max_charoffset();
                for _ in 0..char_count {
                    match direction {
                        Direction::Forward => {
                            if head >= max_offset {
                                break;
                            }
                            let next = cmp::min(max_offset, head + 1);

                            if let Some('\n') = buffer.char_at(next) {
                                if keep_selection {
                                    // When selecting (operator-pending), treat the newline as a counted step.
                                    head = next;
                                } else {
                                    let after_next = cmp::min(max_offset, next + 1);
                                    if let Some('\n') = buffer.char_at(after_next) {
                                        // If two chars away is a newline, we have an empty line below
                                        // us that we want to land on
                                        head = next;
                                    } else {
                                        // If two chars away is not a newline, skip the end-of-line newline
                                        head = after_next;
                                    }
                                }
                            } else {
                                head = next;
                            }
                        }
                        Direction::Backward => {
                            if head <= CharOffset::from(1) {
                                break;
                            }
                            let prev = head.saturating_sub(&CharOffset::from(1));

                            if let Some('\n') = buffer.char_at(prev) {
                                if keep_selection {
                                    // When selecting (operator-pending), treat the newline as a counted step.
                                    head = prev;
                                } else {
                                    let prev2 = prev.saturating_sub(&CharOffset::from(1));
                                    if let Some('\n') = buffer.char_at(prev2) {
                                        // If two chars before is a newline, we have an empty line above
                                        // us that we want to land on
                                        head = prev;
                                    } else {
                                        // If two chars before is not a newline, skip the end-of-line newline
                                        head = prev2;
                                    }
                                }
                            } else {
                                // Normal move
                                head = prev;
                            }
                        }
                    }
                }
            }

            SelectionOffsets {
                head,
                tail: if keep_selection { selection.tail } else { head },
            }
        });

        self.vim_set_selections(new_selections, AutoScrollBehavior::Selection, ctx);
    }

    /// Vertical cursor movement for vim in the code editor.
    /// Treats movement as logical lines (ignores soft-wrap rows).
    pub fn vim_move_vertical_by_offset(
        &mut self,
        count: u32,
        direction: TextDirection,
        keep_selection: bool,
        ctx: &mut ModelContext<Self>,
    ) {
        let buffer = self.content().as_ref(ctx);
        let selection_model = self.buffer_selection.as_ref(ctx);
        let current_selections = selection_model.selection_offsets();

        // Determine desired column for each selection. If goal_xs exist, interpret them as columns;
        // otherwise initialize from current buffer columns.
        let goal_cols: Vec<u32> =
            if let Some(existing) = self.selection.as_ref(ctx).goal_xs.as_ref() {
                existing
                    .iter()
                    .map(|col| col.as_pixels().as_f32().round() as u32)
                    .collect()
            } else {
                current_selections
                    .iter()
                    .map(|sel| sel.head.to_buffer_point(buffer).column)
                    .collect()
            };

        let max_row = buffer.max_point().row;

        let new_selections_vec: Vec<_> = current_selections
            .iter()
            .enumerate()
            .map(|(i, current_selection)| {
                let cursor = current_selection.head;
                let point = cursor.to_buffer_point(buffer);

                let target_row = match direction {
                    TextDirection::Backwards => point.row.saturating_sub(count),
                    TextDirection::Forwards => cmp::min(max_row, point.row.saturating_add(count)),
                };

                let line_len = buffer.line_len(target_row);
                let new_col = cmp::min(goal_cols[i], line_len);
                let new_offset = Point::new(target_row, new_col).to_buffer_char_offset(buffer);

                SelectionOffsets {
                    head: new_offset,
                    tail: if keep_selection {
                        current_selection.tail
                    } else {
                        new_offset
                    },
                }
            })
            .collect();

        if let Ok(new_selections) = Vec1::try_from_vec(new_selections_vec) {
            self.vim_set_selections(new_selections, AutoScrollBehavior::Selection, ctx);

            // Update goal_xs to the desired columns (stored as ColumnUnit::Pixels for
            // consistency with the GUI SelectionModel pixel path)
            let goal_pixels: Vec<_> = goal_cols
                .into_iter()
                .map(|c| ColumnUnit::Pixels((c as usize).into_pixels()))
                .collect();
            self.selection.update(ctx, |selection, _| {
                selection.goal_xs = Vec1::try_from_vec(goal_pixels).ok();
            });
        }
    }

    /// Move cursor to the absolute beginning or end of the line.
    /// Unlike move_to_line_start/end, this always goes to column 0 or the line end regardless of whitespace.
    pub fn vim_move_to_line_bound(
        &mut self,
        bound: LineBound,
        keep_selection: bool,
        ctx: &mut ModelContext<Self>,
    ) {
        let current_selections = self.selections(ctx);
        let content = self.content().as_ref(ctx);

        let new_selections = current_selections.mapped(|selection_offset| {
            let cursor_offset = selection_offset.head;
            let point = cursor_offset.to_buffer_point(content);

            let new_column = match bound {
                LineBound::Start => 0,
                LineBound::End => content.line_len(point.row),
            };

            let new_offset = Point::new(point.row, new_column).to_buffer_char_offset(content);

            SelectionOffsets {
                head: new_offset,
                tail: if keep_selection {
                    selection_offset.tail
                } else {
                    new_offset
                },
            }
        });

        self.vim_set_selections(new_selections, AutoScrollBehavior::Selection, ctx);
    }

    /// Move by paragraph boundaries for vim motions.
    pub fn vim_move_by_paragraph(
        &mut self,
        count: u32,
        direction: &Direction,
        keep_selection: bool,
        ctx: &mut ModelContext<Self>,
    ) {
        let buffer = self.content().as_ref(ctx);
        let selection_model = self.buffer_selection.as_ref(ctx);
        let current_selections = selection_model.selection_offsets();
        let max = buffer.max_charoffset();
        let new_selections = current_selections.mapped(|selection| {
            let mut offset = selection.head;
            match direction {
                Direction::Forward => {
                    for _ in 0..count {
                        offset = find_next_paragraph_end(buffer, offset).unwrap_or(max);
                    }
                }
                Direction::Backward => {
                    for _ in 0..count {
                        offset = find_previous_paragraph_start(buffer, offset)
                            .unwrap_or(CharOffset::from(1));
                    }
                }
            }
            SelectionOffsets {
                head: offset,
                tail: if keep_selection {
                    selection.tail
                } else {
                    offset
                },
            }
        });

        self.vim_set_selections(new_selections, AutoScrollBehavior::Selection, ctx);
    }

    /// Navigate by words using vim-specific word boundaries.
    pub fn vim_navigate_word(
        &mut self,
        direction: Direction,
        bound: WordBound,
        word_type: WordType,
        word_count: u32,
        ctx: &mut ModelContext<Self>,
    ) {
        let buffer = self.content().as_ref(ctx);
        let selection_model = self.buffer_selection.as_ref(ctx);
        let current_selections = selection_model.selection_offsets();

        let new_selections = current_selections.mapped(|selection| {
            let start_offset = selection.head;

            let end_offset = match vim_word_iterator_from_offset(
                start_offset,
                buffer,
                direction,
                bound,
                word_type,
            ) {
                Ok(boundaries) => boundaries
                    .take(word_count as usize)
                    .last()
                    .unwrap_or(start_offset),
                _ => start_offset,
            };

            SelectionOffsets {
                head: end_offset,
                tail: end_offset,
            }
        });

        self.vim_set_selections(new_selections, AutoScrollBehavior::Selection, ctx);
    }

    pub fn vim_select_for_char_motion(
        &mut self,
        char_motion: &CharacterMotion,
        motion_type: &MotionType,
        operator: &VimOperator,
        operand_count: u32,
        ctx: &mut ModelContext<Self>,
    ) {
        match char_motion {
            CharacterMotion::Right => {
                self.vim_move_horizontal_by_offset(
                    operand_count,
                    &Direction::Forward,
                    true, // keep_selection
                    true, // stop_at_line_boundary
                    ctx,
                );
            }
            CharacterMotion::Left => {
                self.vim_move_horizontal_by_offset(
                    operand_count,
                    &Direction::Backward,
                    true, // keep_selection
                    true, // stop_at_line_boundary
                    ctx,
                );
            }
            CharacterMotion::Down => {
                self.vim_move_vertical_by_offset(operand_count, TextDirection::Forwards, true, ctx);
            }
            CharacterMotion::Up => {
                self.vim_move_vertical_by_offset(
                    operand_count,
                    TextDirection::Backwards,
                    true,
                    ctx,
                );
            }
            CharacterMotion::WrappingLeft => {
                self.vim_move_horizontal_by_offset(
                    operand_count,
                    &Direction::Backward,
                    true,  // keep_selection
                    false, // don't stop_at_line_boundary (allows wrapping)
                    ctx,
                );
            }
            CharacterMotion::WrappingRight => {
                self.vim_move_horizontal_by_offset(
                    operand_count,
                    &Direction::Forward,
                    true,  // keep_selection
                    false, // don't stop_at_line_boundary (allows wrapping)
                    ctx,
                );
            }
        }

        let include_newline = operator.includes_trailing_newline();
        if *motion_type == MotionType::Linewise {
            self.vim_extend_selection_linewise(
                include_newline,
                *operator == VimOperator::Delete,
                ctx,
            );
        }
    }

    pub fn vim_select_to_line(
        &mut self,
        line_number: u32,
        motion_type: &MotionType,
        operator: &VimOperator,
        ctx: &mut ModelContext<Self>,
    ) {
        let buffer = self.content().as_ref(ctx);
        let current_selections = self.buffer_selection.as_ref(ctx).selection_offsets();
        let target_row = line_number.max(1).min(buffer.max_point().row);
        let new_selections = current_selections.mapped(|selection| SelectionOffsets {
            head: Point::new(target_row, 0).to_buffer_char_offset(buffer),
            tail: selection.head,
        });
        self.vim_set_selections(new_selections, AutoScrollBehavior::Selection, ctx);

        if *motion_type == MotionType::Linewise {
            self.vim_extend_selection_linewise(
                operator.includes_trailing_newline(),
                *operator == VimOperator::Delete,
                ctx,
            );
        }
    }

    pub fn vim_select_for_word_motion(
        &mut self,
        word_motion: &WordMotion,
        word_count: u32,
        motion_type: &MotionType,
        operator: &VimOperator,
        ctx: &mut ModelContext<Self>,
    ) {
        let WordMotion {
            direction,
            bound,
            word_type,
        } = word_motion;

        let buffer = self.content().as_ref(ctx);
        let selection_model = self.buffer_selection.as_ref(ctx);
        let current_selections = selection_model.selection_offsets();
        let new_selections = current_selections.mapped(|selection| {
            let start_offset = selection.head;
            let (cursor_position, selection_start) = match vim_word_iterator_from_offset(
                start_offset,
                buffer,
                *direction,
                *bound,
                *word_type,
            ) {
                Ok(boundaries) => {
                    let mut target_pos = boundaries
                        .take(word_count as usize)
                        .last()
                        .unwrap_or(start_offset);

                    // Apply vim word boundary quirks and calculate selection boundaries
                    match direction {
                        Direction::Forward => {
                            // `de`, unlike other word motions, will include character it lands on
                            // in the operation.
                            if *bound == WordBound::End {
                                target_pos += 1;
                            } else if *bound == WordBound::Start && word_count == 1 {
                                // `dw`, cannot traverse a newline unless the count > 1. We have
                                // to check this range for newlines and cut the range short in that
                                // case.
                                let text = buffer.text_in_range(start_offset..target_pos);
                                if let Some(newline_pos) = text.as_str().find('\n') {
                                    target_pos = start_offset + newline_pos;
                                }
                            }
                            (target_pos, start_offset)
                        }
                        Direction::Backward => {
                            // `db` will traverse *but not delete* a newline if the count is 1 and
                            // the cursor starts on column zero and the line above is not empty.
                            let mut actual_start = start_offset;
                            if *bound == WordBound::Start
                                && word_count == 1
                                && let Ok(mut char_iter) = buffer.chars_rev_at(start_offset)
                                && char_iter.next().is_some_and(|c| c == '\n')
                                && char_iter.next().is_some_and(|c| c != '\n')
                            {
                                actual_start -= 1;
                            }
                            (target_pos, actual_start)
                        }
                    }
                }
                _ => (start_offset, start_offset),
            };

            SelectionOffsets {
                head: cursor_position,
                tail: selection_start,
            }
        });

        self.vim_set_selections(new_selections, AutoScrollBehavior::Selection, ctx);

        let include_newline = operator.includes_trailing_newline();
        if *motion_type == MotionType::Linewise {
            self.vim_extend_selection_linewise(
                include_newline,
                *operator == VimOperator::Delete,
                ctx,
            );
        }
    }

    pub fn vim_select_for_line_motion(
        &mut self,
        line_motion: &LineMotion,
        operand_count: u32,
        motion_type: &MotionType,
        operator: &VimOperator,
        ctx: &mut ModelContext<Self>,
    ) {
        match line_motion {
            LineMotion::Start => {
                self.vim_move_to_line_bound(LineBound::Start, true, ctx);
            }
            LineMotion::End => {
                // For $ with count, move down lines first
                if operand_count > 1 {
                    self.vim_move_vertical_by_offset(
                        operand_count - 1,
                        TextDirection::Forwards,
                        true,
                        ctx,
                    );
                }
                self.vim_move_to_line_bound(LineBound::End, true, ctx);
            }
            LineMotion::FirstNonWhitespace => {
                self.vim_move_to_first_nonwhitespace(true, ctx);
            }
        }

        let include_newline = operator.includes_trailing_newline();
        if *motion_type == MotionType::Linewise {
            self.vim_extend_selection_linewise(
                include_newline,
                *operator == VimOperator::Delete,
                ctx,
            );
        }
    }

    pub fn vim_select_for_first_nonwhitespace_motion(
        &mut self,
        nonws_motion: &FirstNonWhitespaceMotion,
        motion_type: &MotionType,
        operator: &VimOperator,
        operand_count: u32,
        ctx: &mut ModelContext<Self>,
    ) {
        match nonws_motion {
            FirstNonWhitespaceMotion::Up => {
                self.vim_move_vertical_by_offset(
                    operand_count,
                    TextDirection::Backwards,
                    true,
                    ctx,
                );
            }
            FirstNonWhitespaceMotion::Down => {
                self.vim_move_vertical_by_offset(operand_count, TextDirection::Forwards, true, ctx);
            }
            FirstNonWhitespaceMotion::DownMinusOne => {
                if operand_count > 0 {
                    self.vim_move_vertical_by_offset(
                        operand_count - 1,
                        TextDirection::Forwards,
                        true,
                        ctx,
                    );
                }
            }
        };

        self.vim_move_to_first_nonwhitespace(true, ctx);

        let include_newline = operator.includes_trailing_newline();
        if *motion_type == MotionType::Linewise {
            self.vim_extend_selection_linewise(
                include_newline,
                *operator == VimOperator::Delete,
                ctx,
            );
        }
    }

    pub fn vim_select_to_buffer_bound(
        &mut self,
        direction: TextDirection,
        ctx: &mut ModelContext<Self>,
    ) {
        let buffer = self.content().as_ref(ctx);
        let selection_model = self.buffer_selection.as_ref(ctx);
        let current_selections = selection_model.selection_offsets();

        let new_selections = current_selections.mapped(|selection| {
            let cursor_pos = selection.head;

            let target_pos = match direction {
                TextDirection::Backwards => Point::new(0, 0).to_buffer_char_offset(buffer),
                TextDirection::Forwards => buffer.max_charoffset(),
            };

            SelectionOffsets {
                head: target_pos,
                tail: cursor_pos,
            }
        });

        self.vim_set_selections(new_selections, AutoScrollBehavior::Selection, ctx);
    }

    /// Select from cursor to buffer start (for dgg command).
    pub fn vim_select_to_buffer_start(&mut self, ctx: &mut ModelContext<Self>) {
        self.vim_select_to_buffer_bound(TextDirection::Backwards, ctx);
    }

    /// Select from cursor to buffer end (for dG command).
    pub fn vim_select_to_buffer_end(&mut self, ctx: &mut ModelContext<Self>) {
        self.vim_select_to_buffer_bound(TextDirection::Forwards, ctx);
    }

    pub fn vim_move_to_last_line(&mut self, ctx: &mut ModelContext<Self>) {
        let has_trailing_empty_line = self
            .content()
            .as_ref(ctx)
            .text_with_line_ending()
            .into_string()
            .ends_with('\n');
        let (max_offset, max_row) = {
            let buffer = self.content().as_ref(ctx);
            (buffer.max_charoffset(), buffer.max_point().row)
        };
        if has_trailing_empty_line {
            self.vim_set_selections(
                vec1![SelectionOffsets {
                    head: max_offset,
                    tail: max_offset,
                }],
                AutoScrollBehavior::Selection,
                ctx,
            );
        } else {
            self.jump_to_line_column(max_row as usize, None, ctx);
        }
    }

    pub fn vim_extend_selection_linewise(
        &mut self,
        include_newline: bool,
        consume_preceding_newline_at_eof: bool,
        ctx: &mut ModelContext<Self>,
    ) {
        let buffer = self.content().as_ref(ctx);
        let selection_model = self.buffer_selection.as_ref(ctx);
        let current_selections = selection_model.selection_offsets();
        let max_offset = buffer.max_charoffset();
        let has_trailing_empty_line = self
            .content()
            .as_ref(ctx)
            .text_with_line_ending()
            .into_string()
            .ends_with('\n');

        let new_selections = current_selections.mapped(|selection| {
            let start_pos = selection.tail.min(selection.head);
            let end_pos = selection.tail.max(selection.head);
            if include_newline
                && has_trailing_empty_line
                && start_pos == max_offset
                && end_pos == max_offset
            {
                return SelectionOffsets {
                    head: max_offset,
                    tail: max_offset.saturating_sub(&CharOffset::from(1)),
                };
            }

            let start_point = start_pos.to_buffer_point(buffer);
            let end_point = end_pos.to_buffer_point(buffer);

            let line_start = Point::new(start_point.row, 0).to_buffer_char_offset(buffer);
            let start_of_end_line = Point::new(end_point.row, 0).to_buffer_char_offset(buffer);
            let line_end = if include_newline {
                buffer
                    .containing_line_end(start_of_end_line)
                    .min(buffer.max_charoffset())
            } else {
                // Don't include newline (for change operations)
                buffer.containing_line_end(start_of_end_line) - 1
            };
            let should_consume_preceding_newline = line_end == buffer.max_charoffset()
                && start_point.row > 1
                && consume_preceding_newline_at_eof;
            let line_start = if should_consume_preceding_newline {
                line_start.saturating_sub(&CharOffset::from(1))
            } else {
                line_start
            };

            SelectionOffsets {
                head: line_end,
                tail: line_start,
            }
        });

        self.vim_set_selections(new_selections, AutoScrollBehavior::Selection, ctx);
    }

    fn calculate_text_object_range(
        &self,
        text_object: &VimTextObject,
        cursor_pos: CharOffset,
        operator: Option<&VimOperator>,
        ctx: &ModelContext<Self>,
    ) -> Option<Range<CharOffset>> {
        let buffer = self.content().as_ref(ctx);

        match text_object.object_type {
            TextObjectType::Word(word_type) => match text_object.inclusion {
                TextObjectInclusion::Inner => vim_inner_word(buffer, cursor_pos, word_type),
                TextObjectInclusion::Around => vim_a_word(buffer, cursor_pos, word_type),
            },
            TextObjectType::Paragraph => {
                let paragraph_range = match text_object.inclusion {
                    TextObjectInclusion::Inner => vim_inner_paragraph(buffer, cursor_pos),
                    TextObjectInclusion::Around => vim_a_paragraph(buffer, cursor_pos),
                };
                if operator.is_none() {
                    // `vim_a_paragraph` and `vim_inner_paragraph` do _not_ include the trailing
                    // newline. For other operators, we rely on [`Self::vim_extend_selection_linewise`]
                    // to grow the range to include the newline, but we don't call that for visual
                    // mode expansion of text objects.
                    paragraph_range.map(|range| range.start..range.end + 1)
                } else {
                    paragraph_range
                }
            }
            TextObjectType::Quote(quote_type) => match text_object.inclusion {
                TextObjectInclusion::Inner => vim_inner_quote(buffer, cursor_pos, quote_type),
                TextObjectInclusion::Around => vim_a_quote(buffer, cursor_pos, quote_type),
            },
            TextObjectType::Block(bracket_type) => match text_object.inclusion {
                TextObjectInclusion::Inner => {
                    // For inner blocks, preserve leading padding for change operations
                    // Change operations (c) preserve leading padding, delete operations (d) don't
                    // Visual mode (operator is None) doesn't preserve padding
                    let preserve_leading_padding = operator
                        .map(|op| *op == VimOperator::Change)
                        .unwrap_or(false);
                    vim_inner_block(buffer, cursor_pos, bracket_type, preserve_leading_padding)
                }
                TextObjectInclusion::Around => vim_a_block(buffer, cursor_pos, bracket_type),
            },
        }
    }

    /// Select a vim text object, preserving leading padding for change ops.
    /// If operator is None, does selection for visual mode.
    pub fn vim_select_text_object(
        &mut self,
        text_object: &VimTextObject,
        operator: Option<&VimOperator>,
        ctx: &mut ModelContext<Self>,
    ) {
        let selection_model = self.buffer_selection.as_ref(ctx);
        let current_selections = selection_model.selection_offsets();

        // Visual mode (operator is None): compute and store visual tails
        match operator {
            None => {
                let mut visual_tails: Vec<CharOffset> = Vec::new();

                let new_selections = current_selections.mapped(|selection| {
                    let cursor_pos = selection.head;

                    if let Some(mut range) =
                        self.calculate_text_object_range(text_object, cursor_pos, operator, ctx)
                    {
                        visual_tails.push(range.start);
                        if range.end > range.start {
                            range.end -= 1;
                        }

                        let buffer = self.content().as_ref(ctx);
                        // For visual text objects, start the selection at the beginning of the line
                        // (column = 0) of the computed range end.
                        let end_point = range.end.to_buffer_point(buffer);
                        let new_head = Point::new(end_point.row, 0).to_buffer_char_offset(buffer);
                        SelectionOffsets {
                            head: new_head,
                            tail: new_head,
                        }
                    } else {
                        visual_tails.push(cursor_pos);
                        SelectionOffsets {
                            head: cursor_pos,
                            tail: cursor_pos,
                        }
                    }
                });

                self.vim_set_selections(new_selections, AutoScrollBehavior::Selection, ctx);
                self.vim_visual_tails = visual_tails;
            }
            Some(op) => {
                let new_selections = current_selections.mapped(|selection| {
                    let cursor_pos = selection.head;

                    if let Some(range) =
                        self.calculate_text_object_range(text_object, cursor_pos, operator, ctx)
                    {
                        SelectionOffsets {
                            head: range.end,
                            tail: range.start,
                        }
                    } else {
                        SelectionOffsets {
                            head: cursor_pos,
                            tail: cursor_pos,
                        }
                    }
                });

                self.vim_set_selections(new_selections, AutoScrollBehavior::Selection, ctx);
                if let TextObjectType::Paragraph = text_object.object_type {
                    let include_newline = op.includes_trailing_newline();
                    self.vim_extend_selection_linewise(
                        include_newline,
                        *op == VimOperator::Delete,
                        ctx,
                    );
                }
            }
        }
    }

    /// This method does Vim's "%" command. This command checks if there is a bracket under the
    /// cursor, or to the right of the cursor on the same line. If so, jump to the bracket that
    /// matches it.
    pub fn vim_jump_to_matching_bracket(
        &mut self,
        keep_selection: bool,
        ctx: &mut ModelContext<Self>,
    ) {
        let buffer = self.content().as_ref(ctx);
        let selection_model = self.buffer_selection.as_ref(ctx);
        let current_selections = selection_model.selection_offsets();

        let new_selections = current_selections.mapped(|selection| {
            let cursor = selection.head;

            // Create char iterator from current position to the end of the line
            let line_end = buffer.containing_line_end(selection.head);
            let line_text = buffer.text_in_range(cursor..line_end).into_string();
            let mut iter = line_text.chars();

            let Some(c) = iter.next() else {
                return selection;
            };

            let (bracket, start_offset) = match BracketChar::try_from(c) {
                Ok(bracket) => (bracket, cursor),

                Err(_) => match iter
                    .enumerate()
                    .find_map(|(i, c)| Some((i, BracketChar::try_from(c).ok()?)))
                {
                    None => return selection,
                    Some((i, bracket)) => (bracket, cursor + i + 1),
                },
            };

            if let Some(bracket_position) =
                vim_find_matching_bracket(buffer, &bracket, start_offset)
            {
                SelectionOffsets {
                    head: bracket_position,
                    tail: if keep_selection {
                        cursor
                    } else {
                        bracket_position
                    },
                }
            } else {
                selection
            }
        });

        self.vim_set_selections(new_selections, AutoScrollBehavior::Selection, ctx);
    }

    /// Builds the selection used by operator+`%` motions (`d%`, `c%`, `y%`).
    ///
    /// `vim_jump_to_matching_bracket(true, ctx)` creates a half-open selection from the cursor to
    /// the matching bracket offset. Because operator ranges are half-open, that would leave the
    /// matching bracket char itself outside the deleted/changed/yanked range. Operator motions on
    /// `%` must include that final char (mirroring Vim), so this extends the selection end by one
    /// after the jump — the same adjustment the block editor makes in its
    /// `vim_select_for_matching_bracket`.
    pub fn vim_select_for_matching_bracket(&mut self, ctx: &mut ModelContext<Self>) {
        self.vim_jump_to_matching_bracket(true, ctx);

        let max_offset = self.content().as_ref(ctx).max_charoffset();
        let current_selections = self.buffer_selection.as_ref(ctx).selection_offsets();

        let new_selections = current_selections.mapped(|selection| {
            // A cursor-only selection means no matching bracket was found; leave it untouched.
            if selection.head == selection.tail {
                return selection;
            }
            // The selection end is the larger of head/tail. Extend it by one so the matching
            // bracket char is included in the operator's (half-open) range.
            if selection.head > selection.tail {
                SelectionOffsets {
                    head: cmp::min(selection.head + 1, max_offset),
                    tail: selection.tail,
                }
            } else {
                SelectionOffsets {
                    head: selection.head,
                    tail: cmp::min(selection.tail + 1, max_offset),
                }
            }
        });

        self.vim_set_selections(new_selections, AutoScrollBehavior::Selection, ctx);
    }

    /// This method does Vim's `[` command. It moves to the enclosing bracket around the cursor. It
    /// is similar to the `%` command, but it does not require the cursor to start on a bracket.
    pub fn vim_jump_to_unmatched_bracket(
        &mut self,
        bracket: &BracketChar,
        keep_selection: bool,
        ctx: &mut ModelContext<Self>,
    ) {
        let buffer = self.content().as_ref(ctx);
        let selection_model = self.buffer_selection.as_ref(ctx);
        let current_selections = selection_model.selection_offsets();

        let new_selections = current_selections.mapped(|selection| {
            let cursor = selection.head;

            if let Some(bracket_position) = vim_find_matching_bracket(buffer, bracket, cursor) {
                SelectionOffsets {
                    head: bracket_position,
                    tail: if keep_selection {
                        cursor
                    } else {
                        bracket_position
                    },
                }
            } else {
                selection
            }
        });

        self.vim_set_selections(new_selections, AutoScrollBehavior::Selection, ctx);
    }

    /// Vim find character functionality (f, F, t, T commands)
    /// Searches for a character on the current line and moves the cursor to it or before it
    pub fn vim_find_char(
        &mut self,
        keep_selection: bool,
        occurrence_count: u32,
        motion: &FindCharMotion,
        ctx: &mut ModelContext<Self>,
    ) {
        let buffer = self.content().as_ref(ctx);
        let selection_model = self.buffer_selection.as_ref(ctx);
        let current_selections = selection_model.selection_offsets();

        let new_selections = current_selections.mapped(|selection| {
            let head_point = selection.head.to_buffer_point(buffer);
            let current_column = head_point.column as usize;

            let line_start = buffer.containing_line_start(selection.head);
            let line_end = buffer.containing_line_end(selection.head);
            let line_text = buffer.text_in_range(line_start..line_end).into_string();

            if let Some(new_column) = vim_find_char_on_line(
                &line_text,
                current_column,
                motion,
                occurrence_count,
                keep_selection,
            ) {
                let target_point = Point::new(head_point.row, new_column as u32);
                let new_head = target_point.to_buffer_char_offset(buffer);

                SelectionOffsets {
                    head: new_head,
                    tail: if keep_selection {
                        selection.tail
                    } else {
                        new_head
                    },
                }
            } else {
                // Character not found
                selection
            }
        });

        self.vim_set_selections(new_selections, AutoScrollBehavior::Selection, ctx);
    }

    fn compute_smart_indent_results(
        &self,
        mode: IndentMode,
        ctx: &mut ModelContext<Self>,
    ) -> vec1::Vec1<IndentResult> {
        let buffer = self.content().as_ref(ctx);
        self.selections(ctx).mapped(|selection| {
            let indent_unit = self.syntax_tree.as_ref(ctx).indent_unit();
            let (start, end) = if selection.head > selection.tail {
                (selection.tail, selection.head)
            } else {
                (selection.head, selection.tail)
            };

            let mut position = end.to_buffer_point(buffer);

            // Adjust the position so we calculate the correct smart indentation
            match mode {
                IndentMode::NewlineAbove => {
                    // For indentation, we care about the syntax level of the end of the line above us
                    position.row = position.row.saturating_sub(1);
                    position.column = buffer.line_len(position.row);
                }
                IndentMode::NewlineBelow => {
                    // Want to use end of row position for newline below indent behavior
                    position.column = buffer.line_len(position.row);
                }
                IndentMode::LinewiseChange => {
                    // Want to use the beginning of line indent level for `cc` and newline below
                    position.column = 0;
                }
            };

            // The current indent level of the end selection position.
            let current_indent_num = buffer
                .indented_line_tab_stops(Point::new(position.row, 0).to_buffer_char_offset(buffer))
                .unwrap_or(0);

            // TODO(CLD-558): point and buffer indices off by one
            position.row = position.row.saturating_sub(1);

            let mut levels_to_indent = self
                .syntax_tree
                .as_ref(ctx)
                .indentation_at_point(position, ctx)
                .map(|res| res.delta)
                .unwrap_or(0);

            // Check if the range is wrapped in a bracket for enter behavior.
            //
            // This is relevant in cases like fn {|}, if the cursor is the | and
            // we want to create a higher level of indentation and extra newline
            // when we press enter.
            let range_wrapped_in_bracket = self.range_wrapped_in_bracket(start..end, ctx);
            if range_wrapped_in_bracket {
                // Make sure we don't increase more than one from the current indent level of the line.
                levels_to_indent = (levels_to_indent + 1).min(current_indent_num as u8 + 1);
            }

            let mut insert_before_cursor = String::new();
            if let Some(text) =
                indent_unit.map(|indent_unit| indent_unit.text_with_num_tab_stops(1))
            {
                insert_before_cursor.push_str(&text.as_str().repeat(levels_to_indent.into()));
            }

            IndentResult {
                insert_before_cursor,
            }
        })
    }

    /// Insert a newline above or below the current line with smart indentation
    pub fn vim_newline(&mut self, is_above: bool, ctx: &mut ModelContext<Self>) {
        let indent_mode = if is_above {
            IndentMode::NewlineAbove
        } else {
            IndentMode::NewlineBelow
        };

        let res = self.compute_smart_indent_results(indent_mode, ctx);
        let indents: Vec<String> = res.iter().map(|r| r.insert_before_cursor.clone()).collect();

        if let Ok(indents_vec1) = vec1::Vec1::try_from_vec(indents) {
            let to_insert = format!("{}\n", indents_vec1.first());

            let insert_point = match is_above {
                true => VimInsertPoint::LineStart,
                false => VimInsertPoint::NextLine,
            };

            let offset = to_insert.len();

            let selection_model = self.buffer_selection.clone();
            self.update_content(
                |mut content, ctx| {
                    content.apply_edit(
                        BufferEditAction::VimEvent {
                            text: to_insert,
                            insert_point,
                            cursor_offset_len: offset - 1,
                        },
                        EditOrigin::UserInitiated,
                        selection_model,
                        ctx,
                    );
                },
                ctx,
            )
        }
    }

    /// Insert text for Vim insert-repeat ("3I", "4o", etc.) respecting smart indents for `o` and
    /// `O` commands
    pub fn vim_insert_text(
        &mut self,
        text: &str,
        position: &InsertPosition,
        count: u32,
        ctx: &mut ModelContext<Self>,
    ) {
        use InsertPosition as I;

        let text_to_repeat = match position {
            I::LineAbove | I::LineBelow => {
                let is_above = matches!(position, I::LineAbove);

                let indent_mode = if is_above {
                    IndentMode::NewlineAbove
                } else {
                    IndentMode::NewlineBelow
                };
                let res = self.compute_smart_indent_results(indent_mode, ctx);

                let indents: Vec<String> =
                    res.iter().map(|r| r.insert_before_cursor.clone()).collect();
                let indent = vec1::Vec1::try_from_vec(indents)
                    .map(|v| v.first().clone())
                    .unwrap_or_default();

                let mut indented_text = String::with_capacity(indent.len() + text.len() + 1);
                if is_above {
                    // Insert above: indent + text + newline
                    indented_text.push_str(&indent);
                    indented_text.push_str(text);
                    indented_text.push('\n');
                } else {
                    // Insert below: newline + indent + text
                    indented_text.push('\n');
                    indented_text.push_str(&indent);
                    indented_text.push_str(text);
                }
                indented_text
            }
            _ => text.to_owned(),
        };

        let repeated = text_to_repeat.repeat(count as usize);

        let insert_point = match position {
            I::AtCursor => VimInsertPoint::BeforeCursor,
            I::AfterCursor => VimInsertPoint::AtCursor,
            I::LineFirstNonWhitespace => VimInsertPoint::LineFirstNonWhitespace,
            I::LineEnd => VimInsertPoint::LineEnd,
            I::LineAbove => VimInsertPoint::LineStart,
            I::LineBelow => VimInsertPoint::LineEnd,
        };

        let cursor_offset_len = match position {
            I::LineAbove => {
                // Insert text only handles (count - 1) lines of the repetitions.
                // For the `O` command, we need to move the cursor back down to
                // the end of the new count-line insertion.
                (text_to_repeat.len() * (count + 1) as usize).saturating_sub(1)
            }
            _ => repeated.len().saturating_sub(1),
        };

        let selection_model = self.buffer_selection.clone();
        self.update_content(
            |mut content, ctx| {
                content.apply_edit(
                    BufferEditAction::VimEvent {
                        text: repeated,
                        insert_point,
                        cursor_offset_len,
                    },
                    EditOrigin::UserInitiated,
                    selection_model,
                    ctx,
                );
            },
            ctx,
        );
    }

    /// Change a line (`cc`) with smart indentation
    pub fn vim_change_line_with_smart_indent(&mut self, ctx: &mut ModelContext<Self>) {
        let res = self.compute_smart_indent_results(IndentMode::LinewiseChange, ctx);
        let texts: Vec<(String, usize)> = res
            .iter()
            .map(|r| {
                let indent = r.insert_before_cursor.clone();
                (indent, r.insert_before_cursor.chars().count())
            })
            .collect();
        if let Ok(texts_vec1) = vec1::Vec1::try_from_vec(texts) {
            let selection_model = self.buffer_selection.clone();
            self.update_content(
                |mut content, ctx| {
                    content.apply_edit(
                        BufferEditAction::InsertForEachSelection { texts: &texts_vec1 },
                        EditOrigin::UserTyped,
                        selection_model,
                        ctx,
                    );
                },
                ctx,
            );
        }
    }

    /// Apply a case transformation after adjusting selections with the provided closure.
    pub fn apply_case_transformation_with_selection_change(
        &mut self,
        selection_change: impl FnOnce(&mut FileViewModel, &mut ModelContext<FileViewModel>),
        transform: CaseTransform,
        ctx: &mut ModelContext<Self>,
    ) {
        selection_change(self, ctx);

        let buffer = self.content().as_ref(ctx);
        let selection_model = self.buffer_selection.as_ref(ctx);
        let ranges = selection_model.selections_to_offset_ranges();

        let edits_vec: Vec<(String, Range<CharOffset>)> = ranges
            .iter()
            .map(|range| {
                let original = buffer.text_in_range(range.clone()).into_string();
                let transformed = transform.apply_to(original);
                (transformed, range.clone())
            })
            .collect();

        if let Ok(edits) = vec1::Vec1::try_from_vec(edits_vec) {
            let selection_model = self.buffer_selection.clone();
            self.update_content(
                |mut content, ctx| {
                    content.apply_edit(
                        BufferEditAction::InsertAtCharOffsetRanges { edits: &edits },
                        EditOrigin::UserInitiated,
                        selection_model,
                        ctx,
                    );
                },
                ctx,
            );
        }

        // Clear selection after transformation
        self.vim_clear_selections(ctx);
    }

    /// Transform the current selections without changing them first (useful for Visual mode).
    pub fn transform_current_selections_case(
        &mut self,
        transform: CaseTransform,
        ctx: &mut ModelContext<Self>,
    ) {
        let buffer = self.content().as_ref(ctx);
        let selection_model = self.buffer_selection.as_ref(ctx);
        let ranges = selection_model.selections_to_offset_ranges();

        let edits_vec: Vec<(String, Range<CharOffset>)> = ranges
            .iter()
            .map(|range| {
                let original = buffer.text_in_range(range.clone()).into_string();
                let transformed = transform.apply_to(original);
                (transformed, range.clone())
            })
            .collect();

        if let Ok(edits) = vec1::Vec1::try_from_vec(edits_vec) {
            let selection_model = self.buffer_selection.clone();
            self.update_content(
                |mut content, ctx| {
                    content.apply_edit(
                        BufferEditAction::InsertAtCharOffsetRanges { edits: &edits },
                        EditOrigin::UserInitiated,
                        selection_model,
                        ctx,
                    );
                },
                ctx,
            );
        }

        self.vim_clear_selections(ctx);
    }

    /// Toggle the case of the next `count` characters on the current line and move the cursor forward.
    pub fn vim_toggle_case_chars(&mut self, count: u32, ctx: &mut ModelContext<Self>) {
        // Determine how many characters to toggle on this line
        let buffer = self.content().as_ref(ctx);
        let current_offset = self.selections(ctx).first().head;
        let point = current_offset.to_buffer_point(buffer);
        let line_len = buffer.line_len(point.row);
        let max_count = line_len.saturating_sub(point.column);
        let chars_to_toggle = u32::min(count, max_count);

        // Select from current cursor position forward by chars_to_toggle
        let new_selections = self.selections(ctx).mapped(|selection| SelectionOffsets {
            head: selection.head,
            tail: selection.head + chars_to_toggle as usize,
        });
        self.vim_set_selections(new_selections, AutoScrollBehavior::None, ctx);

        // Apply toggle-case to the current selections
        self.transform_current_selections_case(CaseTransform::Toggle, ctx);

        // Move the cursor to the right by the number of toggled characters
        if chars_to_toggle > 0 {
            self.vim_move_horizontal_by_offset(
                chars_to_toggle,
                &Direction::Forward,
                false,
                true,
                ctx,
            );
        }
    }
}

/// Returns the range of the word surrounding the given offset.
fn get_word_range_at_offset(
    buffer: &Buffer,
    offset: CharOffset,
    word_boundary_policy: Option<WordBoundariesPolicy>,
) -> Option<Range<CharOffset>> {
    use warp_editor::content::buffer::{ToBufferCharOffset, ToBufferPoint};
    use warpui::text::TextBuffer;
    use warpui::text::words::is_default_word_boundary;

    let word_boundary_policy = word_boundary_policy.unwrap_or(WordBoundariesPolicy::Default);
    let mut word_found_at: Option<CharOffset> = None;
    let mut cursor_offset = offset;

    if let Ok(chars) = buffer.chars_at(offset) {
        for c in chars {
            if c == '\n' {
                // Do not cross line boundaries when searching for the nearest word
                break;
            }
            if !is_default_word_boundary(c) {
                word_found_at = Some(cursor_offset);
                break;
            }
            // advance one character
            cursor_offset += 1;
        }
    }

    let found_offset = word_found_at?;
    let found_point = found_offset.to_buffer_point(buffer);

    let word_start_point = buffer
        .word_starts_backward_from_offset_inclusive(found_point)
        .ok()
        .map(|iter| iter.with_policy(&word_boundary_policy))
        .and_then(|mut iter| iter.next())
        .unwrap_or(found_point);

    let word_end_point = buffer
        .word_ends_from_offset_exclusive(found_point)
        .ok()
        .map(|iter| iter.with_policy(&word_boundary_policy))
        .and_then(|mut iter| iter.next())
        .unwrap_or(found_point);

    let word_start = word_start_point.to_buffer_char_offset(buffer);
    let word_end = word_end_point.to_buffer_char_offset(buffer);

    if word_start < word_end {
        Some(word_start..word_end)
    } else {
        None
    }
}
