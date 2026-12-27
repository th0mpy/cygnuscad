"""The objects and functions of OpenSCAD for designs written in Python.

An object is a piece of a design in OpenSCAD's own language: what is in front
of the objects it is made of. Only `mesh` and `textmetrics` need an answer from
OpenSCAD while a design runs, and get it with `_ask`.
"""
import builtins as _b
import itertools as _i
import math as _m

__all__ = [
    "square", "circle", "polygon", "text", "textmetrics", "cube", "cylinder", "sphere", "polyhedron",
    "translate", "rotate", "scale", "mirror", "multmatrix", "divmatrix", "offset", "roof", "color", "show",
    "linear_extrude", "rotate_extrude", "union", "difference", "intersection", "hull", "minkowski", "fill",
    "resize", "projection", "surface", "mesh", "render", "align", "group", "openscad",
]

_shown = None
_numbers = _i.count()


# Values

def _is_number(v):
    return _b.isinstance(v, (int, float)) and not _b.isinstance(v, bool)


def _is_list(v):
    return _b.isinstance(v, (list, tuple))


def _write(v):
    """A value as OpenSCAD reads it."""
    if v is None:
        return "undef"
    if _b.isinstance(v, bool):
        return "true" if v else "false"
    if _b.isinstance(v, str):
        for a, b in (("\\", "\\\\"), ('"', '\\"'), ("\n", "\\n"), ("\t", "\\t"), ("\r", "\\r")):
            v = v.replace(a, b)
        return '"' + v + '"'
    if _is_list(v):
        return "[" + ",".join(_write(x) for x in v) + "]"
    if _b.isinstance(v, float):
        if _m.isnan(v):
            return "(0/0)"
        if _m.isinf(v):
            return "(1/0)" if v > 0 else "(-1/0)"
    return _b.repr(v)


def _call(name, **parameters):
    given = (k + "=" + _write(v) for k, v in parameters.items() if v is not None)
    return name + "(" + ",".join(given) + ")"


def _vector(v, least, most, default, error):
    """Numbers for some directions, or one for all."""
    if _is_number(v):
        return [v] * _b.len(default)
    if not _is_list(v) or not least <= _b.len(v) <= most or not _b.all(_is_number(x) for x in v):
        raise TypeError(error)
    return _b.list(v) + _b.list(default[_b.len(v):])


def _flag(v, name):
    if v is None or _b.isinstance(v, bool):
        return _b.bool(v)
    raise TypeError("Unknown Value for %s parameter" % name)


def _number(v, name):
    if v is not None and not _is_number(v):
        raise TypeError("must be real number, not %s (%s)" % (_b.type(v).__name__, name))
    return v


def _whole(v):
    return _b.max(1, _b.int(v))


def _smoothness(given):
    """How fine curves are: an argument, a variable of the design, or the default."""
    import sys
    main = sys.modules.get("__main__")
    out = {}
    for name, default, least in (("fn", 0, 0), ("fe", 0, 0), ("fa", 12, 0.01), ("fs", 2, 0.01)):
        v = given.pop(name, None)
        if not _is_number(v):
            v = _b.getattr(main, name, None)
        out["$" + name] = _b.max(v if _is_number(v) else default, least)
    if given:
        raise TypeError("unexpected argument '%s'" % _b.next(_b.iter(given)))
    if not out["$fe"]:
        del out["$fe"]
    return out


# Matrices are lists of four rows

def _identity():
    return [[1.0 if i == j else 0.0 for j in _b.range(4)] for i in _b.range(4)]


def _is_matrix(m):
    return _is_list(m) and _b.len(m) == 4 and _b.all(
        _is_list(r) and _b.len(r) == 4 and _b.all(_is_number(x) for x in r) for r in m)


def _times(a, b):
    return [[_b.float(_b.sum(a[i][k] * b[k][j] for k in _b.range(4))) for j in _b.range(4)] for i in _b.range(4)]


def _inverse(m):
    rows = [[_b.float(x) for x in r] + e for r, e in _b.zip(m, _identity())]
    for i in _b.range(4):
        best = _b.max(_b.range(i, 4), key=lambda r: _b.abs(rows[r][i]))
        rows[i], rows[best] = rows[best], rows[i]
        if rows[i][i] == 0:
            raise TypeError("Matrix cannot be inverted")
        rows[i] = [x / rows[i][i] for x in rows[i]]
        for r in _b.range(4):
            if r != i:
                f = rows[r][i]
                rows[r] = [x - f * y for x, y in _b.zip(rows[r], rows[i])]
    return [r[4:] for r in rows]


def _scaling(v):
    return [[v[0], 0, 0, 0], [0, v[1], 0, 0], [0, 0, v[2], 0], [0, 0, 0, 1]]


def _moving(v):
    return [[1, 0, 0, v[0]], [0, 1, 0, v[1]], [0, 0, 1, v[2]], [0, 0, 0, 1]]


def _sin_cos(degrees):
    """Exact where the angle is."""
    a = degrees % 360
    exact = {0: (0.0, 1.0), 30: (0.5, None), 60: (None, 0.5), 90: (1.0, 0.0), 120: (None, -0.5), 150: (0.5, None),
             180: (0.0, -1.0), 210: (-0.5, None), 240: (None, -0.5), 270: (-1.0, 0.0), 300: (None, 0.5),
             330: (-0.5, None)}.get(a, (None, None))
    r = _m.radians(a)
    return (_m.sin(r) if exact[0] is None else exact[0], _m.cos(r) if exact[1] is None else exact[1])


def _turning(a, v):
    if v is None and _is_list(a) and _b.all(_is_number(x) for x in a):
        (sx, cx), (sy, cy), (sz, cz) = (_sin_cos(x) for x in (_b.list(a[:3]) + [0, 0, 0])[:3])
        return [[cy * cz, cz * sx * sy - cx * sz, cx * cz * sy + sx * sz, 0],
                [cy * sz, cx * cz + sx * sy * sz, -cz * sx + cx * sy * sz, 0],
                [-sy, cy * sx, cx * cy, 0], [0, 0, 0, 1]]
    if _is_number(a) and _is_list(v) and _b.len(v) == 3 and _b.all(_is_number(x) for x in v):
        length = _m.sqrt(_b.sum(x * x for x in v))
        if length == 0:
            return _identity()
        x, y, z = (c / length for c in v)
        s, c = _sin_cos(a)
        d = 1 - c
        return [[c + x * x * d, x * y * d - z * s, x * z * d + y * s, 0],
                [y * x * d + z * s, c + y * y * d, y * z * d - x * s, 0],
                [z * x * d - y * s, z * y * d + x * s, c + z * z * d, 0], [0, 0, 0, 1]]
    raise TypeError("Invalid arguments to rotate()")


# Objects

class openscad:
    """An object. Whatever is stored in it goes along with its transformations."""

    def __init__(self, head="", parts=()):
        d = _b.object.__setattr__
        d(self, "_head", head)
        d(self, "_parts", _b.tuple(parts))
        d(self, "_number", _b.next(_numbers))
        d(self, "_values", {"origin": _identity()})

    def __getattribute__(self, name):
        get = _b.object.__getattribute__
        if not name.startswith("_"):
            v = get(self, "_values").get(name)
            if v is not None:
                return v
        return get(self, name)

    def __setattr__(self, name, value):
        self._values[name] = value

    def __getitem__(self, name):
        return self._values.get(name)

    def __setitem__(self, name, value):
        self._values[name] = value

    def __repr__(self):
        return "OpenSCAD (%d)" % self._number

    __str__ = __repr__

    def __or__(self, other):
        return self if other is None else _join("union", self, other)

    def __ror__(self, other):
        return self if other is None else _join("union", other, self)

    def __and__(self, other):
        return _join("intersection", self, other)

    def __rand__(self, other):
        return _join("intersection", other, self)

    def __sub__(self, other):
        if other is None:
            return self
        if _is_list(other) and other and (_is_number(other[0]) or _is_list(other[0])):
            return _place(self, other, lambda v: _moving([-x for x in v]))
        return _join("difference", self, other)

    def __rsub__(self, other):
        return _join("difference", other, self)

    def __add__(self, v):
        return _place(self, v, _moving)

    def __mul__(self, v):
        return _place(self, v, _scaling)

    def translate(self, v=None):
        return translate(self, v)

    def rotate(self, a, v=None):
        return rotate(self, a, v)

    def scale(self, v):
        return scale(self, v)

    def mirror(self, v):
        return mirror(self, v)

    def multmatrix(self, m):
        return multmatrix(self, m)

    def divmatrix(self, m):
        return divmatrix(self, m)

    def align(self, refmat, objmat=None):
        return align(self, refmat, objmat)

    def offset(self, r=None, delta=None, chamfer=None, **curves):
        return offset(self, r, delta, chamfer, **curves)

    def roof(self, method=None, convexity=2, **curves):
        return roof(self, method, convexity, **curves)

    def color(self, c=None, alpha=1.0):
        return color(self, c, alpha)

    def linear_extrude(self, *args, **parameters):
        return linear_extrude(self, *args, **parameters)

    def rotate_extrude(self, *args, **parameters):
        return rotate_extrude(self, *args, **parameters)

    def resize(self, newsize=None, auto=None, convexity=2):
        return resize(self, newsize, auto, convexity)

    def projection(self, cut=None, convexity=2):
        return projection(self, cut, convexity)

    def render(self, convexity=2):
        return render(self, convexity)

    def mesh(self, triangulate=None):
        return mesh(self, triangulate)

    def show(self):
        show(self)

    def union(self, *others):
        return _csg("union", (self,) + others)

    def difference(self, *others):
        return _csg("difference", (self,) + others)

    def intersection(self, *others):
        return _csg("intersection", (self,) + others)


def _object(o, where):
    """One object. Several in a list are joined."""
    if _b.isinstance(o, openscad):
        return o
    if _is_list(o) and _b.all(_b.isinstance(x, openscad) for x in o):
        out = openscad("union()", o)
        if o:
            out._values.update(o[-1]._values)
        return out
    raise TypeError("Invalid type for Object in " + where)


def _csg(name, args):
    try:
        return openscad(name + "()", [_object(o, name) for o in args])
    except TypeError:
        raise TypeError("Error during parsing %s. arguments must be solids or arrays." % name) from None


def _join(name, a, b):
    parts = []
    for o, side in ((a, "left"), (b, "right")):
        try:
            parts.append(_object(o, name))
        except TypeError:
            raise TypeError("invalid argument %s to operator" % side) from None
    return _merged(openscad(name + "()", parts))


def _merged(out):
    # The first one counts most.
    for p in _b.reversed(out._parts):
        out._values.update(p._values)
    return out


def _moved(o, m, change, where):
    """An object with everything in it, or only a matrix, after a transformation."""
    if _is_matrix(o):
        return change(o)
    o = _object(o, where)
    out = openscad("multmatrix(" + _write(m) + ")", [o])
    for k, v in o._values.items():
        out._values[k] = change(v) if _is_matrix(v) else v
    return out


def _directions(m, columns):
    """Transforms the first columns of a matrix, leaving out how `m` moves."""
    def change(raw):
        out = [[_b.float(x) for x in r] for r in raw]
        for j in _b.range(columns):
            for i in _b.range(3):
                out[i][j] = _b.float(_b.sum(m[i][k] * raw[k][j] for k in _b.range(3)))
        return out
    return change


def _shift(m):
    def change(raw):
        return [[_b.float(x) + (m[i][3] if j == 3 and i < 3 else 0) for j, x in _b.enumerate(r)]
                for i, r in _b.enumerate(raw)]
    return change


def _place(o, v, make):
    """In one place, or a copy in each of several."""
    several = _is_list(v) and v and _b.all(_is_list(x) for x in v)
    default = [1, 1, 1] if make is _scaling else [0, 0, 0]
    error = "invalid argument right to operator"
    places = [make(_vector(x, 2, 3, default, error)) for x in (v if several else [v])]
    if _b.len(places) == 1:
        return _moved(o, places[0], _shift(places[0]), "translate")
    o = _object(o, "translate")
    return openscad("union()", [openscad("multmatrix(" + _write(m) + ")", [o]) for m in places])


def _design(o):
    """All of an object as text. Not recursive, as objects can be very deep."""
    out, todo = [], [o]
    while todo:
        x = todo.pop()
        if _b.isinstance(x, str):
            out.append(x)
        elif not x._parts:
            out.append(x._head + ("{}\n" if x._head.endswith("union()") else ";\n"))
        elif _b.len(x._parts) == 1:
            out.append(x._head + "\n")
            todo.append(x._parts[0])
        else:
            out.append(x._head + "{\n")
            todo.append("}\n")
            todo.extend(_b.reversed(x._parts))
    return "".join(out)


# Shapes

def cube(size=None, center=None):
    size = [1, 1, 1] if size is None else _vector(size, 3, 3, [1, 1, 1], "Invalid Cube dimensions")
    if _b.min(size) <= 0:
        raise TypeError("Cube Dimensions must be positive")
    return openscad(_call("cube", size=size, center=_flag(center, "center")))


def _radius(name, r, d):
    for n, v in (("r", _number(r, "r")), ("d", _number(d, "d"))):
        if v is not None and v <= 0:
            raise TypeError("Parameter %s must be positive" % n)
    if r is not None and d is not None:
        raise TypeError("Cant specify r and d at the same time for " + name)
    return r if r is not None else d / 2.0 if d is not None else 1


def sphere(r=None, d=None, style=None, **curves):
    curves = _smoothness(curves)
    if style not in (None, "orig", "octa"):
        raise TypeError('Unknown value for style parameter, must be "orig" or "octa"')
    return openscad(_call("sphere", r=_radius("sphere", r, d), style=style, **curves))


def cylinder(h=None, r1=None, r2=None, center=None, r=None, d=None, d1=None, d2=None, **curves):
    curves = _smoothness(curves)
    if _number(h, "h") is not None and h <= 0:
        raise TypeError("Cylinder height must be positive")
    if _number(d, "d") is not None and d <= 0:
        raise TypeError("Cylinder d must be positive")
    for n, v in (("r1", r1), ("r2", r2), ("d1", d1), ("d2", d2)):
        if _number(v, n) is not None and v < 0:
            raise TypeError("Cylinder %s must not be negative" % n)
    if r1 is not None:
        low, high = r1, r1 if r2 is None else r2
    elif d1 is not None and d2 is not None:
        low, high = d1 / 2.0, d2 / 2.0
    elif _number(r, "r") is not None:
        low = high = r
    else:
        low = high = 1 if d is None else d / 2.0
    h = 1 if h is None else h
    return openscad(_call("cylinder", h=h, r1=low, r2=high, center=_flag(center, "center"), **curves))


def _points(points, count, name):
    if not _is_list(points):
        raise TypeError("%s points must be a list of coordinates" % name.capitalize())
    if not points:
        raise TypeError("There must at least be one point in the " + name)
    for p in points:
        if not _is_list(p) or _b.len(p) != count or not _b.all(_is_number(x) for x in p):
            raise TypeError("Coordinate must exactly contain %d numbers" % count)
    return points


def _indices(lists, count, what):
    for l in lists:
        if not _is_list(l):
            raise TypeError(what + " must be a list of indices")
        for i in l:
            if not _b.isinstance(i, int) or not 0 <= i < count:
                raise TypeError("Polyhedron Point Index out of range")
    return lists


def polyhedron(points, faces, convexity=2, triangles=None):
    faces = faces if triangles is None else triangles
    _points(points, 3, "polyhedron")
    if not _is_list(faces):
        raise TypeError("Polyhedron faces must be a list of indices")
    if not faces:
        raise TypeError("must specify at least 1 face")
    _indices(faces, _b.len(points), "Polyhedron Face")
    if _b.min(_b.len(f) for f in faces) < 3:
        raise TypeError("Polyhedron Face must sepcify at least 3 indices")
    return openscad(_call("polyhedron", points=points, faces=faces, convexity=_whole(convexity)))


def square(dim=None, center=None):
    dim = [1, 1] if dim is None else _vector(dim, 2, 2, [1, 1], "Invalid Square dimensions")
    return openscad(_call("square", size=dim, center=_flag(center, "center")))


def circle(r=None, d=None, **curves):
    curves = _smoothness(curves)
    return openscad(_call("circle", r=_radius("circle", r, d), **curves))


def polygon(points, paths=None, convexity=2):
    _points(points, 2, "polygon")
    if paths is not None:
        if not _is_list(paths) or not paths:
            raise TypeError("must specify at least 1 path when specified")
        _indices(paths, _b.len(points), "Polygon path")
    return openscad(_call("polygon", points=points, paths=paths, convexity=_whole(convexity)))


def text(text, size=1.0, font=None, spacing=1.0, direction="ltr", language="en", script="latin", halign="left",
         valign="baseline", **curves):
    curves = _smoothness(curves)
    return openscad(_call("text", text=text, size=size, font=font, spacing=spacing, direction=direction,
                          language=language, script=script, halign=halign, valign=valign, **curves))


def textmetrics(text, size=1.0, font=None, spacing=1.0, direction="ltr", language="en", script="latin",
                halign="left", valign="baseline"):
    names = ["ascent", "descent", "offset", "advance", "position", "size"]
    call = _call("textmetrics", text=text, size=size, font=font, spacing=spacing, direction=direction,
                 language=language, script=script, halign=halign, valign=valign)
    values = _ask({"value": "let(t=%s)[%s]" % (call, ",".join("t." + n for n in names))})
    if values is None or None in values:
        raise TypeError("Invalid Metric")
    return _b.dict(_b.zip(names, values))


def surface(file, center=None, convexity=2, invert=None):
    return openscad(_call("surface", file=file, center=_flag(center, "center"), invert=_flag(invert, "invert"),
                          convexity=_whole(convexity)))


# Transformations

def translate(obj, v=None):
    return obj if v is None else _place(obj, v, _moving)


def scale(obj, v):
    v = _vector(v, 2, 3, [1, 1, 1], "Invalid vector specifiaction in scale, use 1 to 3 ordinates.")
    m = _scaling(v)
    return _moved(obj, m, _directions(m, 3), "scale")


def rotate(obj, a, v=None):
    m = _turning(a, v)
    return _moved(obj, m, _directions(m, 4), "rotate")


def mirror(obj, v):
    v = _vector(v, 2, 3, [1, 0, 0], "Invalid vector specifiaction in mirror")
    square_ = _b.sum(x * x for x in v)
    m = _identity()
    if square_:
        for i in _b.range(3):
            for j in _b.range(3):
                m[i][j] -= 2 * v[i] * v[j] / square_
    return _moved(obj, m, _directions(m, 3), "mirror")


def _matrix(m):
    if not _is_matrix(m):
        raise TypeError("Matrix vector should be 4x4 array")
    w = m[3][3]
    return m if w in (0, 1) else [[x / w for x in r] for r in m]


def multmatrix(obj, m):
    m = _matrix(m)
    return _moved(obj, m, lambda raw: _times(m, raw), "multmatrix")


def divmatrix(obj, m):
    m = _inverse(_matrix(m))
    return _moved(obj, m, lambda raw: _times(m, raw), "multmatrix")


def align(obj, refmat, objmat=None):
    if not _b.isinstance(obj, openscad):
        raise TypeError("Must specify Object as 1st parameter")
    m = refmat if _is_matrix(refmat) else _identity()
    if _is_matrix(objmat):
        m = _times(m, _inverse(objmat))
    return _moved(obj, m, lambda raw: _times(m, raw), "align")


def color(obj, c=None, alpha=1.0):
    o = _object(obj, "color")
    if _is_list(c) or _is_number(c):
        head = _call("color", c=_vector(c, 3, 4, [0, 0, 0, alpha], "Unknown color representation"))
    elif _b.isinstance(c, str):
        head = _call("color", c=c, alpha=alpha)
    else:
        raise TypeError("Unknown color representation")
    out = openscad(head, [o])
    out._values.update(o._values)
    return out


def resize(obj, newsize=None, auto=None, convexity=2):
    if newsize is not None:
        newsize = _vector(newsize, 3, 3, [0, 0, 0], "Invalid resize dimensions")
    head = _call("resize", newsize=newsize, auto=auto, convexity=convexity)
    return openscad(head, [_object(obj, "resize")])


def offset(obj, r=None, delta=None, chamfer=None, **curves):
    curves = _smoothness(curves)
    if _number(r, "r") is not None:
        size = {"r": r}
    elif _number(delta, "delta") is not None:
        size = {"delta": delta, "chamfer": _flag(chamfer, "chamfer")}
    else:
        size = {"r": 1}
    return openscad(_call("offset", **size, **curves), [_object(obj, "offset")])


def roof(obj, method=None, convexity=2, **curves):
    curves = _smoothness(curves)
    method = method if method in ("voronoi", "straight") else "voronoi"
    return openscad(_call("roof", method=method, convexity=_whole(convexity), **curves), [_object(obj, "roof")])


def linear_extrude(obj, height=None, convexity=1, origin=None, scale=None, center=None, slices=1, segments=0,
                   twist=None, **curves):
    curves = _smoothness(curves)
    o = _object(obj, "linear_extrude")
    given = {"height": 1}
    if _is_number(height):
        given = {"height": height}
    elif height is not None:
        v = _vector(height, 3, 3, [0, 0, 1], "Invalid height in linear_extrude")
        given = {"height": _m.sqrt(_b.sum(x * x for x in v)), "v": v}
    if scale is not None:
        scale = _vector(scale, 2, 2, [1, 1], "Invalid scale in linear_extrude")
    head = _call("linear_extrude", **given, convexity=_whole(convexity), scale=scale,
                 center=_flag(center, "center"), slices=slices if slices > 1 else None,
                 segments=segments if segments > 1 else None, twist=_number(twist, "twist"), **curves)
    return openscad(head, [o])


def rotate_extrude(obj, convexity=1, scale=1.0, angle=360.0, twist=None, origin=None, offset=None, v=None,
                   method=None, **curves):
    curves = _smoothness(curves)
    angle = 360 if angle <= -360 else angle
    head = _call("rotate_extrude", angle=angle, start=0, convexity=convexity if convexity > 0 else 2, **curves)
    return openscad(head, [_object(obj, "rotate_extrude")])


def projection(obj, cut=None, convexity=2):
    cut = cut is True or _b.isinstance(cut, str) and cut.lower() == "cut"
    return openscad(_call("projection", cut=cut, convexity=convexity), [_object(obj, "projection")])


def render(obj, convexity=2):
    return openscad(_call("render", convexity=convexity), [_object(obj, "render")])


def group(obj):
    return openscad("group()", [_object(obj, "group")])


# Several objects

def union(*objects):
    return _merged(_csg("union", objects))


def difference(*objects):
    return _merged(_csg("difference", objects))


def intersection(*objects):
    return _merged(_csg("intersection", objects))


def hull(*objects):
    return _csg("hull", objects)


def fill(*objects):
    return _csg("fill", objects)


def minkowski(obj, convexity=2):
    if not _is_list(obj) or not _b.all(_b.isinstance(o, openscad) for o in obj):
        raise TypeError("minkowski input data must be shapes")
    return openscad(_call("minkowski", convexity=convexity), obj)


# Results

def mesh(obj, triangulate=None):
    """Points and faces of a solid, or the outlines of a flat shape."""
    r = _ask({"mesh": _design(_object(obj, "mesh")), "triangulate": triangulate is True})
    return (r[0], r[1]) if r and r[2] else r and r[0]


def show(obj):
    """What is shown last is the design."""
    global _shown
    _shown = _object(obj, "show")
