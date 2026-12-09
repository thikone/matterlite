// SPDX-License-Identifier: AGPL-3.0-only
// Derived from warp-terminal `app/src/editor/view/model/mod.rs` (the Vim operations of
// `EditorModel` and the `Edits` hooks they use) @ 5bb7bcc6a — adapted for MatterLite.
// Original: Copyright (C) 2020-2026 Denver Technologies, Inc.

//! What Vim commands do to the composer's text and selections (M6 step 12b): cursor motions by
//! count, operator selections, text objects, Visual-mode ranges, case changes and the registers.
//! `EditorView_vim.rs` maps the Vim state machine's events onto these.

use std::cmp;
use std::mem;

use itertools::FoldWhile::{Continue, Done};
use vim::vim::{
    BracketChar, CharacterMotion, Direction, FindCharMotion, FirstNonWhitespaceMotion, LineMotion,
    MotionType, TextObjectInclusion, TextObjectType, VimOperator, WordBound, WordMotion,
};
use vim::{
    find_next_paragraph_end, find_previous_paragraph_start, vim_a_block, vim_a_paragraph,
    vim_a_quote, vim_a_word, vim_find_char_on_line, vim_find_matching_bracket, vim_inner_block,
    vim_inner_paragraph, vim_inner_quote, vim_inner_word, vim_word_iterator_from_offset,
};

use super::buffer::AnchorBias;
use super::*;
use warpui::SingletonEntity as _;
use warpui::text::words::is_default_word_boundary;

use crate::vim_registers::VimRegisters;

impl<C, B, U, G> Edits<C, B, U, G>
where
    C: FnOnce(&mut EditorModel, &mut ModelContext<EditorModel>),
    B: FnOnce(&EditorModel, &mut ModelContext<EditorModel>),
    U: FnOnce(&mut EditorModel, &mut ModelContext<EditorModel>),
    G: FnOnce(&mut EditorModel, &mut ModelContext<EditorModel>),
{
    /// An intermediate callback between `change_selections` and `update_buffer`.
    /// The model provided by the callback is _not_ mutable.
    pub fn with_before_buffer_edit<T>(self, before_buffer_edit: T) -> Edits<C, T, U, G>
    where
        T: FnOnce(&EditorModel, &mut ModelContext<EditorModel>),
    {
        Edits {
            change_selections_callback: self.change_selections_callback,
            before_buffer_edit_callback: Some(before_buffer_edit),
            update_buffer: self.update_buffer,
            post_buffer_edit_change_selections_callback: self
                .post_buffer_edit_change_selections_callback,
        }
    }

    /// Allows callers to specify a callback to update the selection state
    /// after the buffer has been updated.
    pub fn with_post_buffer_edit_change_selections<T>(
        self,
        post_buffer_edit_change_selections: T,
    ) -> Edits<C, B, U, T>
    where
        T: FnOnce(&mut EditorModel, &mut ModelContext<EditorModel>),
    {
        Edits {
            change_selections_callback: self.change_selections_callback,
            before_buffer_edit_callback: self.before_buffer_edit_callback,
            update_buffer: self.update_buffer,
            post_buffer_edit_change_selections_callback: Some(post_buffer_edit_change_selections),
        }
    }
}

impl EditorModel {
    /// Set all selection ranges back to a single cursor originating at the start anchor.
    pub fn deselect(&mut self, ctx: &mut ModelContext<Self>) {
        let mut new_selections = self.selections(ctx).clone();
        let buffer = self.buffer(ctx);
        for selection in new_selections.iter_mut() {
            let Ok(anchor) = buffer.anchor_at(selection.start(), AnchorBias::Left) else {
                continue;
            };
            selection.set_selection(Selection::single_cursor(anchor));
            selection.goal_start_column = None;
            selection.goal_end_column = None;
        }
        self.change_selections(new_selections, ctx);
    }

    /// Move each cursor to the column with the left-most non-whitespace character.
    pub fn cursor_line_start_non_whitespace(
        &mut self,
        keep_selection: bool,
        ctx: &mut ModelContext<Self>,
    ) {
        self.move_cursor(
            keep_selection,
            |buffer, selection| {
                let start = selection.head().to_point(buffer).unwrap();
                let line = buffer.line(start.row).unwrap();
                let non_whitespace =
                    line.chars().position(|c| !c.is_whitespace()).unwrap_or(0) as u32;
                Point::new(start.row, non_whitespace)
            },
            ctx,
        );
    }

    /// Whichever columns the selection range(s) start and end on their respective rows, extend the
    /// range to include whole lines. Set `include_newline` to `true` to add a trailing (preferred)
    /// or leading newline.
    pub fn extend_selection_linewise(
        &mut self,
        include_newline: bool,
        ctx: &mut ModelContext<Self>,
    ) {
        self.selection_line_start(ctx);
        self.selection_line_end(ctx);
        if include_newline {
            self.include_newline_in_selection(ctx);
        }
    }

    /// Like [`Self::extend_selection_linewise`] except this accounts for the case where visual mode
    /// allows the block cursor to be on top of the newline at the end of a line.
    fn extend_selection_linewise_visual_mode(
        &mut self,
        include_newline: bool,
        ctx: &mut ModelContext<Self>,
    ) {
        self.selection_line_start(ctx);

        // Specialized "line end" logic here
        self.move_cursor(
            /* keep_selection */ true,
            |buffer, selection| {
                let end = selection.end().to_point(buffer).unwrap();
                // If the selection ends on column 0, that's actually because the block cursor was
                // on the newline of the above line. In that case, treat it as already on the line
                // end.
                if end.column == 0 {
                    end
                } else {
                    Point::new(end.row, buffer.line_len(end.row).unwrap())
                }
            },
            ctx,
        );

        if include_newline {
            self.include_newline_in_selection(ctx);
        }
    }

    /// This method does Vim's "%" command. This command checks if there is a bracket under the
    /// cursor, or to the right of the cursor on the same line. If so, jump to the bracket that
    /// matches it.
    pub fn vim_move_cursor_to_matching_bracket(
        &mut self,
        keep_selection: bool,
        ctx: &mut ModelContext<Self>,
    ) {
        self.move_cursor(
            keep_selection,
            |buffer, selection| {
                let offset = selection
                    .head()
                    .to_char_offset(buffer)
                    .expect("selection must be a valid CharOffset");

                // Create an iterator to determine the starting point for the search. Vim will only
                // consider starting points on the current line.
                let mut iter = buffer
                    .chars_at(offset)
                    .expect("infallible with a valid CharOffset")
                    .take_while(|c| *c != '\n');

                // Start by checking the char under the current cursor position.
                let Some(c) = iter.next() else {
                    return offset;
                };
                let (bracket, start_offset) = match BracketChar::try_from(c) {
                    // If the current char is a bracket, match that.
                    Ok(bracket) => (bracket, offset),
                    // If not, move forward on this line until we find a bracket, and begin the
                    // search there.
                    Err(_) => match iter
                        .enumerate()
                        .find_map(|(i, c)| Some((i, BracketChar::try_from(c).ok()?)))
                    {
                        None => return offset,
                        Some((i, bracket)) => (bracket, offset + i + 1),
                    },
                };
                vim_find_matching_bracket(buffer, &bracket, start_offset).unwrap_or(offset)
            },
            ctx,
        );
    }

    /// This method does Vim's `[` command. It moves to the enclosing bracket around the cursor. It
    /// is similar to the `%` command, but it does not require the cursor to start on a bracket.
    pub fn vim_move_cursor_to_unmatched_bracket(
        &mut self,
        bracket: &BracketChar,
        keep_selection: bool,
        ctx: &mut ModelContext<Self>,
    ) {
        self.move_cursor(
            keep_selection,
            |buffer, selection| {
                let offset = selection
                    .head()
                    .to_char_offset(buffer)
                    .expect("selection must be a valid CharOffset");

                vim_find_matching_bracket(buffer, bracket, offset).unwrap_or(offset)
            },
            ctx,
        );
    }

    /// Expand the selection to the operand for a visual mode command.
    pub fn vim_visual_selection_range(
        &mut self,
        motion_type: MotionType,
        include_newline: bool,
        ctx: &mut ModelContext<Self>,
    ) {
        let buffer = self.buffer(ctx);
        let vim_visual_tails = mem::take(&mut self.vim_visual_tails);
        let new_selections = self
            .selections(ctx)
            .iter()
            .zip(vim_visual_tails.iter())
            .filter_map(|(selection, visual_tail)| {
                let mut end = selection.head().to_char_offset(buffer).ok()?;
                let mut start = visual_tail.to_char_offset(buffer).ok()?;
                if start > end {
                    mem::swap(&mut start, &mut end);
                }
                let max_offset = buffer.max_point().to_char_offset(buffer).ok()?;
                // Visual mode includes the char under the block cursor for operators.
                // For linewise, only include +1 if it won't move onto the next line (i.e., the
                // current char at `end` is not a newline).
                if end < max_offset
                    && (motion_type != MotionType::Linewise
                        || buffer
                            .chars_at(end)
                            .is_ok_and(|mut it| it.next().unwrap_or_default() != '\n'))
                {
                    end += 1;
                }
                Some(start..end)
            })
            .collect_vec();
        let _ = self.select_ranges_by_offset(new_selections, ctx);
        if motion_type == MotionType::Linewise {
            self.extend_selection_linewise_visual_mode(include_newline, ctx);
        }
    }

    /// Implements moving left/right using buffer offsets instead of the DisplayMap.
    ///
    /// This is necessary for two reasons:
    ///
    /// 1. The `DisplayMap` doesn't get updated until the current event handler
    ///    has finished running.
    ///    This means we can't call any function that relies on the `DisplayMap`
    ///    in an event handler if the buffer has been edited because it will be
    ///    out of date.
    ///
    /// 2. Functions that move the cursor, such as move_up and move_left, rely
    ///    on the `DisplayMap` to translate buffer offsets into `DisplayPoints`.
    ///    This means those movement functions don't work in unit tests,
    ///    unless the window is forcibly painted first.
    ///
    /// Why stop at a line boundary? In Vim mode, moving sideways using h/l
    /// and the left/right arrow keys only navigates within a line, instead
    /// of wrapping around to the line above or below.
    pub fn move_cursors_by_offset(
        &mut self,
        char_count: u32,
        direction: &Direction,
        keep_selection: bool,
        stop_at_line_boundary: bool,
        ctx: &mut ModelContext<Self>,
    ) {
        self.move_cursor(
            keep_selection,
            |buffer, selection| {
                let head = selection
                    .head()
                    .to_char_offset(buffer)
                    .expect("Selection head must be valid CharOffset");

                let offset_change = if stop_at_line_boundary {
                    let head_point = head
                        .to_point(buffer)
                        .expect("Selection head must be valid Point");
                    match direction {
                        // When moving left, there are <current column> characters
                        // between the current position and the start of the line.
                        // Respect the line boundary by moving at most that number
                        // of characters.
                        Direction::Backward => u32::min(head_point.column, char_count),
                        Direction::Forward => {
                            let line_len = buffer
                                .line_len(head_point.row)
                                .expect("Selection head row should have a length");
                            // When moving right, there are (line_len - <current column>)
                            // characters between the current position and the end of the
                            // line. Respect the line boundary by moving at most that
                            // number of characters.
                            u32::min(line_len.saturating_sub(head_point.column), char_count)
                        }
                    }
                } else {
                    char_count
                };

                match direction {
                    Direction::Backward => head.saturating_sub(&(offset_change as usize).into()),
                    Direction::Forward => {
                        let max_offset = buffer
                            .max_point()
                            .to_char_offset(buffer)
                            .expect("Buffer::max_point must be valid CharOffset");
                        cmp::min(max_offset, head + offset_change as usize)
                    }
                }
            },
            ctx,
        );
    }

    /// Implements moving left/right using buffer offsets, skipping past newlines.
    /// See `move_cursors_by_offset` for an explanation of why we use buffer offsets
    /// instead of the DisplayMap.
    ///
    /// This behavior is used by space/backspace navigation in Vim mode.
    pub fn move_cursor_ignoring_newlines(
        &mut self,
        char_count: u32,
        direction: &Direction,
        keep_selection: bool,
        ctx: &mut ModelContext<Self>,
    ) {
        self.move_cursor(
            keep_selection,
            |buffer, selection| {
                let head = selection
                    .head()
                    .to_char_offset(buffer)
                    .expect("Selection head must be valid CharOffset");

                match direction {
                    Direction::Backward => {
                        let offset_change = buffer
                            .chars_rev_at(head)
                            .expect("Buffer must have characters at the current head.")
                            .enumerate()
                            .fold_while(0, |chars_so_far, (rev_index, c)| {
                                if chars_so_far < char_count {
                                    if c == '\n' {
                                        Continue(chars_so_far)
                                    } else {
                                        Continue(chars_so_far + 1)
                                    }
                                } else {
                                    Done(rev_index as u32)
                                }
                            })
                            .into_inner();
                        head.saturating_sub(&(offset_change as usize).into())
                    }
                    Direction::Forward => {
                        let offset_change = buffer
                            .chars_at(head)
                            .expect("Buffer must have characters at the current selection head.")
                            .enumerate()
                            .fold_while(0, |chars_so_far, (index, c)| {
                                if chars_so_far < char_count {
                                    if c == '\n' {
                                        Continue(chars_so_far)
                                    } else {
                                        Continue(chars_so_far + 1)
                                    }
                                } else {
                                    Done(index as u32)
                                }
                            })
                            .into_inner();
                        let max_offset = buffer
                            .max_point()
                            .to_char_offset(buffer)
                            .expect("Buffer::max_point must be valid CharOffset");
                        cmp::min(max_offset, head + offset_change as usize)
                    }
                }
            },
            ctx,
        );
    }

    /// Implements moving up using buffer offsets instead of the DisplayMap.
    ///
    /// This is necessary for two reasons:
    ///
    /// 1. The `DisplayMap` doesn't get updated until the current event handler
    ///    has finished running.
    ///    This means we can't call any function that relies on the `DisplayMap`
    ///    in an event handler if the buffer has been edited because it will be
    ///    out of date.
    ///
    /// 2. Functions that move the cursor, such as move_up and move_left, rely
    ///    on the `DisplayMap` to translate buffer offsets into `DisplayPoints`.
    ///    This means those movement functions don't work in unit tests,
    ///    unless the window is forcibly painted first.
    pub fn move_up_by_offset(&mut self, count: u32, ctx: &mut ModelContext<Self>) {
        let buffer = self.buffer(ctx);
        let mut new_selections = self.selections(ctx).clone();
        for selection in new_selections.iter_mut() {
            let mut point = selection
                .head()
                .to_point(buffer)
                .expect("Selection head must be a valid Point");
            point.row = point.row.saturating_sub(count);
            let goal_column = match selection.goal_end_column {
                Some(goal_column) => cmp::max(goal_column, point.column),
                None => point.column,
            };
            point.column = u32::min(
                goal_column,
                buffer.line_len(point.row).unwrap_or(point.column),
            );
            let Ok(cursor) = buffer.anchor_at(point, AnchorBias::Left) else {
                continue;
            };
            selection.set_selection(Selection::single_cursor(cursor));
            selection.goal_start_column = Some(goal_column);
            selection.goal_end_column = Some(goal_column);
        }
        self.change_selections(new_selections, ctx);
    }

    /// Implements moving down using buffer offsets instead of the DisplayMap.
    ///
    /// This is necessary for two reasons:
    ///
    /// 1. The `DisplayMap` doesn't get updated until the current event handler
    ///    has finished running.
    ///    This means we can't call any function that relies on the `DisplayMap`
    ///    in an event handler if the buffer has been edited because it will be
    ///    out of date.
    ///
    /// 2. Functions that move the cursor, such as move_up and move_left, rely
    ///    on the `DisplayMap` to translate buffer offsets into `DisplayPoints`.
    ///    This means those movement functions don't work in unit tests,
    ///    unless the window is forcibly painted first.
    pub fn move_down_by_offset(&mut self, count: u32, ctx: &mut ModelContext<Self>) {
        let buffer = self.buffer(ctx);
        let max_point = buffer.max_point();
        let mut new_selections = self.selections(ctx).clone();
        for selection in new_selections.iter_mut() {
            let mut point = selection
                .head()
                .to_point(buffer)
                .expect("Selection head must be a valid Point");
            point.row = cmp::min(point.row + count, max_point.row);
            let goal_column = match selection.goal_end_column {
                Some(goal_column) => cmp::max(goal_column, point.column),
                None => point.column,
            };
            point.column = cmp::min(
                goal_column,
                buffer.line_len(point.row).unwrap_or(point.column),
            );
            let Ok(cursor) = buffer.anchor_at(point, AnchorBias::Left) else {
                continue;
            };
            selection.set_selection(Selection::single_cursor(cursor));
            selection.goal_start_column = Some(goal_column);
            selection.goal_end_column = Some(goal_column);
        }
        self.change_selections(new_selections, ctx);
    }

    /// See if the character `c` exists on the line of the cursor(s) in the specified direction. If
    /// it does, move the cursor there.
    pub fn vim_find_char(
        &mut self,
        keep_selection: bool,
        occurrence_count: u32,
        motion: &FindCharMotion,
        ctx: &mut ModelContext<Self>,
    ) {
        self.move_cursor(
            keep_selection,
            |buffer, selection| {
                let point = selection
                    .head()
                    .to_point(buffer)
                    .expect("selection head must be a valid Point");
                let Ok(line) = buffer.line(point.row) else {
                    return point;
                };
                let column = point.column as usize;

                if let Some(new_column) =
                    vim_find_char_on_line(&line, column, motion, occurrence_count, keep_selection)
                {
                    Point::new(point.row, new_column as u32)
                } else {
                    point
                }
            },
            ctx,
        );
    }

    /// Toggle case for the selected region.
    /// This function currently only supports a single selection.
    pub fn toggle_selection_case(&mut self, ctx: &mut ModelContext<Self>) {
        let buffer = self.buffer(ctx);
        // Currently, this only supports a single selection.
        let selection = self.first_selection(ctx);
        let selection_len = {
            let offsets = selection.to_offset(buffer);
            offsets
                .start
                .as_usize()
                .saturating_sub(offsets.end.as_usize())
        };
        let new_chars = buffer
            .chars_at(selection.start().to_owned())
            .expect("buffer should have characters at the Selection start")
            .take(selection_len)
            .map(|char_at_cursor| match char_at_cursor {
                c if c.is_lowercase() => c.to_uppercase().next().unwrap_or(c),
                c if c.is_uppercase() => c.to_lowercase().next().unwrap_or(c),
                c => c,
            })
            .collect::<String>();

        self.insert_internal(new_chars.as_str(), None, SelectionInsertion::No, ctx);
    }

    /// Uppercase all characters in the selected region.
    /// This function currently only supports a single selection.
    pub fn selection_to_uppercase(&mut self, ctx: &mut ModelContext<Self>) {
        let buffer = self.buffer(ctx);
        // Currently, this only supports a single selection.
        let selection = self.first_selection(ctx);
        let uppercased = buffer
            .text_for_range(selection.range(buffer))
            .expect("buffer should have text in the selection")
            .to_uppercase();

        self.insert_internal(uppercased.as_str(), None, SelectionInsertion::No, ctx);
    }

    /// Lowercase all characters in the selected region.
    /// This function currently only supports a single selection.
    pub fn selection_to_lowercase(&mut self, ctx: &mut ModelContext<Self>) {
        let buffer = self.buffer(ctx);
        // Currently, this only supports a single selection.
        let selection = self.first_selection(ctx);
        let lowercased = buffer
            .text_for_range(selection.range(buffer))
            .expect("buffer should have text in the selection")
            .to_lowercase();

        self.insert_internal(lowercased.as_str(), None, SelectionInsertion::No, ctx);
    }

    /// Selects one word from each cursor
    pub fn vim_select_words(
        &mut self,
        motion: &WordMotion,
        word_count: u32,
        ctx: &mut ModelContext<Self>,
    ) {
        let WordMotion {
            bound,
            word_type,
            direction,
        } = motion;

        let buffer = self.buffer(ctx);
        let mut new_selections = self.selections(ctx).clone();
        new_selections.iter_mut().for_each(|selection| {
            if let Ok(initial_offset) = selection.end().to_char_offset(buffer)
                && let Ok(boundaries) = vim_word_iterator_from_offset(
                    initial_offset,
                    buffer,
                    *direction,
                    *bound,
                    *word_type,
                )
            {
                let mut word_boundary = boundaries
                    .take(word_count as usize)
                    .last()
                    .unwrap_or(initial_offset);
                let (new_start, new_end) = match direction {
                    // Account for vim word motion quirks across newlines.
                    Direction::Forward => {
                        // `de`, unlike other word motions, will include character it lands on
                        // in the operation.
                        if *bound == WordBound::End {
                            if let Ok(point) = (word_boundary + 1).to_char_offset(buffer) {
                                word_boundary = point;
                            }
                        } else if *bound == WordBound::Start && word_count == 1 {
                            // `dw`, can not traverse a newline unless the count > 1. We have
                            // to check this range for newlines and cut the range short in that
                            // case.
                            if let Ok(mut text) =
                                buffer.chars_for_range(initial_offset..word_boundary)
                                && let Some((i, _)) = text.find_position(|c| *c == '\n')
                            {
                                word_boundary = initial_offset + i;
                            }
                        }
                        (initial_offset, word_boundary)
                    }
                    Direction::Backward => {
                        // `db` will traverse *but not delete* a newline if the count is 1 and
                        // the cursor starts on column zero and the line above is not empty.
                        let mut end = initial_offset;
                        if *bound == WordBound::Start
                            && word_count == 1
                            && let Ok(mut char_iter) = buffer.chars_rev_at(initial_offset)
                            && char_iter.next().is_some_and(|c| c == '\n')
                            && char_iter.next().is_some_and(|c| c != '\n')
                        {
                            end -= 1;
                        }
                        (word_boundary, end)
                    }
                };

                if let Ok(anchor_start) = buffer.anchor_before(new_start) {
                    selection.set_start(anchor_start);
                }
                if let Ok(anchor_end) = buffer.anchor_before(new_end) {
                    selection.set_end(anchor_end);
                }
            }
        });
        self.change_selections(new_selections, ctx);
    }

    pub fn vim_select_for_char_motion(
        &mut self,
        motion: &CharacterMotion,
        motion_type: &MotionType,
        operator: &VimOperator,
        operand_count: u32,
        ctx: &mut ModelContext<Self>,
    ) {
        let include_newline = operator.includes_trailing_newline();
        match motion {
            CharacterMotion::Down => {
                self.extend_selection_below(operand_count, ctx);
            }
            CharacterMotion::Up => {
                self.extend_selection_above(operand_count, ctx);
            }
            CharacterMotion::Left => {
                self.move_cursors_by_offset(
                    operand_count,
                    &Direction::Backward,
                    /* keep_selection */ true,
                    /* stop_at_line_boundary */ true,
                    ctx,
                );
            }
            CharacterMotion::Right => {
                self.move_cursors_by_offset(
                    operand_count,
                    &Direction::Forward,
                    /* keep_selection */ true,
                    /* stop_at_line_boundary */ true,
                    ctx,
                );
            }
            CharacterMotion::WrappingLeft => {
                self.move_cursors_by_offset(
                    operand_count,
                    &Direction::Backward,
                    /* keep_selection */ true,
                    /* stop_at_line_boundary */ false,
                    ctx,
                );
            }
            CharacterMotion::WrappingRight => {
                self.move_cursors_by_offset(
                    operand_count,
                    &Direction::Forward,
                    /* keep_selection */ true,
                    /* stop_at_line_boundary */ false,
                    ctx,
                );
            }
        }
        if *motion_type == MotionType::Linewise {
            self.extend_selection_linewise(include_newline, ctx);
        }
    }

    pub fn vim_select_for_line_motion(
        &mut self,
        motion: &LineMotion,
        count: u32,
        ctx: &mut ModelContext<Self>,
    ) {
        match motion {
            LineMotion::Start => {
                self.cursor_line_start(true /* keep_selection */, ctx)
            }
            LineMotion::FirstNonWhitespace => {
                self.cursor_line_start_non_whitespace(true /* keep_selection */, ctx)
            }
            LineMotion::End => self.cursor_line_end(true /* keep_selection */, ctx),
        };
        self.extend_selection_below(count.saturating_sub(1), ctx);
        // Ensure that the seletion covers the whole line below
        // if it happens to be longer than the current one.
        if motion == &LineMotion::End {
            self.cursor_line_end(true, ctx);
        }
    }

    pub fn vim_select_for_first_nonwhitespace_motion(
        &mut self,
        motion: &FirstNonWhitespaceMotion,
        motion_type: &MotionType,
        operator: &VimOperator,
        operand_count: u32,
        ctx: &mut ModelContext<Self>,
    ) {
        let include_newline = operator.includes_trailing_newline();
        match motion {
            FirstNonWhitespaceMotion::Down => {
                self.extend_selection_below(operand_count, ctx);
            }
            FirstNonWhitespaceMotion::DownMinusOne => {
                self.extend_selection_below(operand_count - 1, ctx);
            }
            FirstNonWhitespaceMotion::Up => {
                self.extend_selection_above(operand_count, ctx);
            }
        }
        self.cursor_line_start_non_whitespace(true /* keep_selection */, ctx);
        if *motion_type == MotionType::Linewise {
            self.extend_selection_linewise(include_newline, ctx);
        }
    }

    pub fn vim_select_for_matching_bracket(&mut self, ctx: &mut ModelContext<Self>) {
        self.vim_move_cursor_to_matching_bracket(/* keep_selection */ true, ctx);

        // Annoyingly, operations which have "%" as an operand will include one
        // additional char on the right side. So, for this case we need to loop
        // through the selections and "manually" increment the selection end
        // after altering the selections with `move_cursor_to_matching_bracket`.
        let buffer = self.buffer(ctx);
        let mut new_selections = self.selections(ctx).clone();
        for selection in new_selections.iter_mut() {
            // Only increment the selection end if a particular selection is
            // actually selecting a range (is _not_ just a cursor). For each
            // selection, `move_cursor_to_matching_bracket` might have had no
            // effect if a matching bracket wasn't found, and those cases leave
            // the cursor as "only a cursor".
            if !selection.is_cursor_only(buffer) {
                let Ok(end_offset) = selection.end().to_char_offset(buffer) else {
                    continue;
                };
                let Ok(new_anchor) = buffer.anchor_at(end_offset + 1, AnchorBias::Right) else {
                    continue;
                };
                selection.set_end(new_anchor);
            }
        }
        self.change_selections(new_selections, ctx);
    }

    pub fn vim_select_text_object(
        &mut self,
        object_type: &TextObjectType,
        inclusion: TextObjectInclusion,
        operator: &VimOperator,
        ctx: &mut ModelContext<Self>,
    ) {
        let new_selections = {
            let buffer = self.buffer(ctx);
            self.selections(ctx)
                .iter()
                .filter_map(|selection| {
                    let offset = selection.head().to_char_offset(buffer).ok()?;
                    match (object_type, inclusion) {
                        (TextObjectType::Word(word_type), TextObjectInclusion::Around) => {
                            vim_a_word(buffer, offset, *word_type)
                        }
                        (TextObjectType::Word(word_type), TextObjectInclusion::Inner) => {
                            vim_inner_word(buffer, offset, *word_type)
                        }
                        (TextObjectType::Paragraph, TextObjectInclusion::Around) => {
                            vim_a_paragraph(buffer, offset)
                        }
                        (TextObjectType::Paragraph, TextObjectInclusion::Inner) => {
                            vim_inner_paragraph(buffer, offset)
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
                            let preserve_leading_padding = *operator == VimOperator::Change;
                            vim_inner_block(buffer, offset, *bracket_type, preserve_leading_padding)
                        }
                    }
                })
                .collect_vec()
        };
        let _ = self.select_ranges_by_offset(new_selections, ctx);
        if let TextObjectType::Paragraph = object_type {
            let include_newline = operator.includes_trailing_newline();
            self.extend_selection_linewise(include_newline, ctx);
        }
    }

    pub fn vim_move_by_paragraph(
        &mut self,
        count: u32,
        direction: &Direction,
        keep_selection: bool,
        ctx: &mut ModelContext<Self>,
    ) {
        let buffer = self.buffer(ctx);
        let max_offset = buffer.len();

        self.move_cursor(
            keep_selection,
            |buffer, selection| {
                let Ok(mut offset) = selection.head().to_char_offset(buffer) else {
                    return selection.head().clone();
                };
                match direction {
                    Direction::Forward => {
                        for _ in 0..count {
                            offset = find_next_paragraph_end(buffer, offset).unwrap_or(max_offset);
                        }
                    }
                    Direction::Backward => {
                        for _ in 0..count {
                            offset =
                                find_previous_paragraph_start(buffer, offset).unwrap_or_default();
                        }
                    }
                }
                buffer
                    .anchor_before(offset)
                    .unwrap_or_else(|_| selection.head().clone())
            },
            ctx,
        );
    }

    /// Returns true iff any selection is past the last character in the line.
    /// In Vim mode, this scenario needs to be corrected (see [`Self::vim_enforce_cursor_line_cap`]).
    pub fn vim_needs_line_capping<C: ModelAsRef>(&self, ctx: &C) -> bool {
        let buffer = self.buffer(ctx);
        self.selections(ctx).iter().any(|selection| {
            let start_pt = selection.start_to_point(buffer);
            let end_pt = selection.end_to_point(buffer);
            let line_len = buffer.line_len(end_pt.row).unwrap_or_default();

            line_len > 0 && (start_pt.column >= line_len || end_pt.column >= line_len)
        })
    }

    /// If the cursor is after the last character in the line, move it back
    /// so that it's covering the last character in the line instead.
    pub fn vim_enforce_cursor_line_cap(&mut self, ctx: &mut ModelContext<Self>) {
        let buffer = self.buffer(ctx);
        let mut new_selections = self.selections(ctx).clone();
        new_selections.iter_mut().for_each(|selection| {
            let start_pt = selection.start_to_point(buffer);
            let end_pt = selection.end_to_point(buffer);
            let line_len = buffer.line_len(end_pt.row).unwrap_or_default();

            if line_len > 0 && start_pt.column >= line_len {
                selection.set_start(
                    buffer
                        .anchor_before(
                            selection
                                .start()
                                .to_char_offset(buffer)
                                .unwrap_or_default()
                                .saturating_sub(&1.into()),
                        )
                        .expect(
                            "Selection start - 1 (checked subtraction) should be a valid Anchor",
                        ),
                );
            }
            if line_len > 0 && end_pt.column >= line_len {
                selection.set_end(
                    buffer
                        .anchor_before(
                            selection
                                .end()
                                .to_char_offset(buffer)
                                .unwrap_or_default()
                                .saturating_sub(&1.into()),
                        )
                        .expect("Selection end - 1 (checked subtraction) should be a valid Anchor"),
                );
            }
        });
        self.change_selections(new_selections, ctx);
    }

    pub fn copy_selection_to_vim_register(
        &self,
        register_name: char,
        motion_type: MotionType,
        ctx: &mut ModelContext<Self>,
    ) {
        let mut text = self.selected_text(ctx);

        // Linewise motions have a special case to handle w.r.t. where the newlines are.
        // All linewise copies should add a trailing, not a leading, newline to the selected
        // content. This is already upheld for most cases when [`Self::extend_selections_to_lines`]
        // had been called, but not when the selection includes the final line in the buffer. In
        // that case, since the final line has no trailing newline to select, a leading newline is
        // selected instead. This method will try to detect that case and correct for it by moving
        // that newline to the end.
        if motion_type == MotionType::Linewise {
            let buffer = self.buffer(ctx);
            let max_point = buffer.max_point();
            // Check if any of the selections extend to the end.
            let selection_at_end = self.selections(ctx).iter().any(|selection| {
                selection
                    .end()
                    .to_point(buffer)
                    .expect("Selection end must be valid Point")
                    == max_point
            });
            if selection_at_end {
                // If they do, first add the trailing newline.
                text.push('\n');
                // We can only be sure we should remove the leading newline if there is only one
                // selection. If there are multiple, it may be that another selection range started
                // on a newline that the user explicitly selected and we don't want to trim in that
                // case.
                #[allow(clippy::assigning_clones)]
                if self.selections(ctx).len() == 1 {
                    text = text.trim_start_matches('\n').to_owned();
                }
            }
        }
        VimRegisters::handle(ctx).update(ctx, |registers, ctx| {
            registers.write_to_register(register_name, text, motion_type, ctx);
        });
    }

    /// Extend the current selection to cover line(s) below its current endpoint.
    /// Ex: buffer contains "abcd\nefg" and self.selections contains "b".
    /// After running this function, self.selections will contain "bcd\ne".
    pub fn extend_selection_below(
        &mut self,
        line_extension_count: u32,
        ctx: &mut ModelContext<Self>,
    ) {
        if line_extension_count == 0 {
            return;
        }
        let buffer = self.buffer(ctx);
        let max_point = self.max_point(ctx);
        let mut new_selections = self.selections(ctx).clone();
        for selection in new_selections.iter_mut() {
            // Move selection end to the next lines.
            let Ok(mut end_point) = selection.end().to_point(buffer) else {
                continue;
            };
            if end_point.row + line_extension_count > max_point.row() {
                end_point.row = max_point.row();
                end_point.column = max_point.column();
            } else {
                end_point.row += line_extension_count;
                let line_len = buffer.line_len(end_point.row).unwrap_or(0);
                end_point.column = u32::min(end_point.column, line_len);
            }
            let Ok(anchor) = buffer.anchor_after(end_point) else {
                continue;
            };
            selection.set_end(anchor);
        }
        self.change_selections(new_selections, ctx);
    }

    /// Extend the current selection to cover line(s) above its current start point.
    /// Ex: buffer contains "abcd\nefg" and self.selections contains "f".
    /// After running this function, self.selections will contain "cd\nef".
    pub fn extend_selection_above(
        &mut self,
        line_extension_count: u32,
        ctx: &mut ModelContext<Self>,
    ) {
        if line_extension_count == 0 {
            return;
        }
        let buffer = self.buffer(ctx);
        let mut new_selections = self.selections(ctx).clone();
        for selection in new_selections.iter_mut() {
            // Move selection start to the previous lines.
            let Ok(mut start_point) = selection.start().to_point(buffer) else {
                continue;
            };
            start_point.row = start_point.row.saturating_sub(line_extension_count);
            start_point.column = u32::min(
                start_point.column,
                buffer
                    .line_len(start_point.row)
                    .unwrap_or(start_point.column),
            );
            let Ok(start_anchor) = buffer.anchor_before(start_point) else {
                continue;
            };
            selection.set_start(start_anchor);
        }
        self.change_selections(new_selections, ctx);
    }

    pub fn vim_set_visual_tail_to_selection_heads<C: ModelAsRef>(&mut self, ctx: &C) {
        self.vim_visual_tails = self
            .selections(ctx)
            .iter()
            .map(|selection| selection.head().clone())
            .collect();
    }

    pub fn vim_set_visual_tails(&mut self, new_tails: Vec<Anchor>) {
        self.vim_visual_tails = new_tails;
    }

    /// Move selection start point to the start of the current line.
    fn selection_line_start(&mut self, ctx: &mut ModelContext<Self>) {
        let buffer = self.buffer(ctx);
        let mut new_selections = self.selections(ctx).clone();
        for selection in new_selections.iter_mut() {
            let Ok(mut start_point) = selection.start().to_point(buffer) else {
                continue;
            };
            start_point.column = 0;
            let Ok(start_anchor) = buffer.anchor_before(start_point) else {
                continue;
            };
            selection.set_start(start_anchor);
        }
        self.change_selections(new_selections, ctx);
    }

    /// Move selection end point to the end of the current line.
    fn selection_line_end(&mut self, ctx: &mut ModelContext<Self>) {
        let buffer = self.buffer(ctx);
        let mut new_selections = self.selections(ctx).clone();
        for selection in new_selections.iter_mut() {
            let Ok(mut end_point) = selection.end().to_point(buffer) else {
                continue;
            };
            let Ok(line_len) = buffer.line_len(end_point.row) else {
                continue;
            };
            end_point.column = line_len;
            let Ok(end_anchor) = buffer.anchor_before(end_point) else {
                continue;
            };
            selection.set_end(end_anchor);
        }
        self.change_selections(new_selections, ctx);
    }

    /// Attempt to include a newline in the selection, if there one.
    /// By default, attempt to select the newline following the selection.
    /// If that's not possible, attempt to select the newline before the selection.
    fn include_newline_in_selection(&mut self, ctx: &mut ModelContext<Self>) {
        let buffer = self.buffer(ctx);
        let mut new_selections = self.selections(ctx).clone();
        new_selections.iter_mut().for_each(|selection| {
            let start = selection
                .start()
                .to_char_offset(buffer)
                .expect("current selection start should have valid char offset");

            let end = selection
                .end()
                .to_char_offset(buffer)
                .expect("current selection end should have valid char offset");

            let start_newline = start.as_usize() > 0
                && buffer
                    .chars_at(start.saturating_sub(&1.into()))
                    .is_ok_and(|mut chars| chars.next().unwrap_or_default() == '\n');
            let end_newline = buffer
                .chars_at(end)
                .is_ok_and(|mut chars| chars.next().unwrap_or_default() == '\n');

            // By default, attempt to select the newline following the line text.
            if end_newline {
                if let Ok(point) = (end + 1).to_point(buffer) {
                    selection.set_end(
                        buffer
                            .anchor_before(point)
                            .expect("valid point should be valid anchor"),
                    );
                }

            // If that's not possible, attempt to select the newline before the line text.
            } else if start_newline
                && let Ok(point) = start.saturating_sub(&1.into()).to_point(buffer)
            {
                selection.set_start(
                    buffer
                        .anchor_before(point)
                        .expect("valid point should be valid anchor"),
                );
            }
        });
        self.change_selections(new_selections, ctx);
    }

    pub fn vim_visual_tails(&self) -> &Vec<Anchor> {
        &self.vim_visual_tails
    }
}

impl Buffer {
    /// This method gets a word "nearest" to a point, where "nearest" means the following:
    /// If the point lands on a word, return that word. If not, move the point forward until word
    /// characters are encountered, skipping over any whitespace or punctuation. Do not check for
    /// word chars behind the point. Do not move passed a newline to look for word chars on the
    /// next line. If, within those constraints, we cannot find word chars, return None. If these
    /// semantics sound strange, it's b/c this is how Vim's "*" and "#" commands work.
    pub fn get_word_nearest_to_point(&self, point: &Point) -> Option<String> {
        let line = self.line(point.row).ok()?;
        // Once we find word-characters, assign this to Some.
        let mut word_found_at: Option<CharOffset> = None;
        // This is the loop counter, which is incremented manually.
        let mut word_char_search_offset = CharOffset::from(point.column as usize);
        for c in line.chars_at(word_char_search_offset).ok()? {
            // If no words exist from this point to the end of the line, then there is nothing to
            // return.
            if c == '\n' {
                return None;
            }
            if !is_default_word_boundary(c) {
                word_found_at = Some(word_char_search_offset);
                break;
            }
            word_char_search_offset += 1;
        }

        let word_start = line
            .word_starts_backward_from_offset_inclusive(word_found_at?)
            .ok()?
            .next()?
            .column as usize;
        let word_end = line
            .word_ends_from_offset_exclusive(word_found_at?)
            .ok()?
            .next()?
            .column as usize;

        Some(
            line.chars()
                .skip(word_start)
                .take(word_end - word_start)
                .collect(),
        )
    }
}
