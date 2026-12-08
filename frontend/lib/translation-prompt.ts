/** Ready-made prompt for external LLMs: the user exports the OCR JSON from
    the transfer modal, pastes this prompt + the JSON into any chatbot, and
    pastes the answer back. English on purpose — better instruction
    compliance; it is data the user pastes into an LLM, not UI copy, so it
    deliberately lives outside the i18n dictionary. */
export const TRANSLATION_PROMPT = `You are translating manga text into natural Persian.

Rules:
- Output ONLY the JSON — no commentary, no code fences.
- Keep the structure exactly: same "project_id", same "[[block-id]]" keys, same "original" values.
- Fill every "translated" with the Persian translation of the matching "original".
- Preserve line breaks as \\n inside the JSON strings.
- Make sound effects and onomatopoeia feel natural for Persian manga readers; transliterate character names.
- Never leave "translated" empty unless "original" is empty.
- Never change "original".

JSON:
`;
