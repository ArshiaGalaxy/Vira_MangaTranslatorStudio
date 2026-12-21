"""Text shaping fallback tests.

Pillow shapes and reorders RTL text only when its Raqm layout is available.
On a machine where the Pillow install was broken/partial, the rendered output
showed disconnected, reversed letters ("ه م ج ر ت" instead of "ترجمه"), and
swapping fonts did not help. The renderer must therefore detect Raqm at
runtime and shape the text itself (arabic_reshaper + python-bidi) when it is
missing, so every machine renders identically.
"""
from unittest import mock

from django.test import SimpleTestCase

from comic_translator import renderer


class ReshapePersianTests(SimpleTestCase):
    def test_raqm_path_passes_logical_text_through(self):
        # Pillow's Raqm layout does shaping and bidi itself; pre-shaping the
        # text would make it process the text twice and scramble it.
        with mock.patch.object(renderer, "_raqm_available", return_value=True):
            self.assertEqual(renderer._reshape_persian("ترجمه"), "ترجمه")

    def test_without_raqm_letters_are_shaped_and_reordered(self):
        with mock.patch.object(renderer, "_raqm_available", return_value=False):
            out = renderer._reshape_persian("ترجمه")
        self.assertNotEqual(out, "ترجمه")
        # The first visual char is the FINAL form of the last logical letter
        # (ه, U+FEEA): the line was shaped AND reordered for RTL display.
        self.assertEqual(out[0], "\uFEEA")

    def test_without_raqm_each_line_is_shaped_independently(self):
        # get_display on the whole block would reorder the lines themselves
        # (the last logical line would render first); each line must be
        # shaped on its own.
        with mock.patch.object(renderer, "_raqm_available", return_value=False):
            lines = renderer._reshape_for_draw("ترجمه\nسلام").split("\n")
        self.assertEqual(len(lines), 2)
        self.assertEqual(lines[0][0], "\uFEEA")  # ه final → line 1 is "ترجمه"
        self.assertEqual(lines[1][0], "\uFEE1")  # م final → line 2 is "سلام"

    def test_without_raqm_latin_words_keep_their_order(self):
        with mock.patch.object(renderer, "_raqm_available", return_value=False):
            out = renderer._reshape_persian("HP شما 20")
        self.assertIn("HP", out)
