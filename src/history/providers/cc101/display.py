"""Display projection shared by the title probe and the private window stream."""
import re

_PASTE = re.compile(r'<(/?)pasted_content id="([a-zA-Z0-9_-]{1,64})">')
_FENCE = re.compile(r' {0,3}(`{3,}|~{3,})(.*)')


def user_text(raw):
    if not isinstance(raw, str) or '<pasted_content ' not in raw:
        return raw
    start = fence = None
    result = []
    cursor = offset = 0
    for line in raw.split('\n'):
        end = offset + len(line)
        text = line.removesuffix('\r')
        mark = _FENCE.fullmatch(text)
        if mark:
            token = mark[1]
            if fence is None:
                fence = token
            elif token.startswith(fence) and not mark[2].strip():
                fence = None
        tag = None if fence else _PASTE.fullmatch(text)
        if tag and not tag[1]:
            if start is not None:  # Don't guess about nested wrappers.
                return raw
            start = (tag[2], offset, end + 1)
        elif tag and start:
            key, opening, body = start
            start = None
            if key == tag[2] and offset > body:
                before = raw[cursor:opening]
                # Claude adds two newlines before a paste, and one at EOF
                # or two before further typed text. Do not strip the body.
                padded = before.endswith('\n\n')
                result.append(before[:-2] if padded else before)
                result.append(raw[body:offset - 1].removesuffix('\r'))
                cursor = end
                if padded or end + 1 == len(raw):
                    cursor = min(end + 1, len(raw))
                    if padded and raw.startswith('\n', cursor):
                        cursor += 1
        offset = end + 1
    if not result:
        return raw
    result.append(raw[cursor:])
    return ''.join(result)
