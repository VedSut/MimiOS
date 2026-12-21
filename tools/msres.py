"""Чтение и запись ресурсов PE-файла (msstyles) через WinAPI: перечисление, извлечение, замена."""
import ctypes, ctypes.wintypes as W, sys
k = ctypes.WinDLL('kernel32', use_last_error=True)
k.LoadLibraryExW.restype = W.HMODULE
k.LoadLibraryExW.argtypes = [W.LPCWSTR, W.HANDLE, W.DWORD]
k.FindResourceW.restype = W.HANDLE
k.FindResourceW.argtypes = [W.HMODULE, ctypes.c_void_p, ctypes.c_void_p]
k.LoadResource.restype = W.HANDLE
k.LoadResource.argtypes = [W.HMODULE, W.HANDLE]
k.LockResource.restype = ctypes.c_void_p
k.LockResource.argtypes = [W.HANDLE]
k.SizeofResource.restype = W.DWORD
k.SizeofResource.argtypes = [W.HMODULE, W.HANDLE]
k.BeginUpdateResourceW.restype = W.HANDLE
k.BeginUpdateResourceW.argtypes = [W.LPCWSTR, W.BOOL]
k.UpdateResourceW.argtypes = [W.HANDLE, ctypes.c_void_p, ctypes.c_void_p, W.WORD, ctypes.c_void_p, W.DWORD]
k.EndUpdateResourceW.argtypes = [W.HANDLE, W.BOOL]
k.FreeLibrary.argtypes = [W.HMODULE]
ENUMNAME = ctypes.WINFUNCTYPE(W.BOOL, W.HMODULE, ctypes.c_void_p, ctypes.c_void_p, ctypes.c_void_p)
ENUMTYPE = ctypes.WINFUNCTYPE(W.BOOL, W.HMODULE, ctypes.c_void_p, ctypes.c_void_p)
ENUMLANG = ctypes.WINFUNCTYPE(W.BOOL, W.HMODULE, ctypes.c_void_p, ctypes.c_void_p, W.WORD, ctypes.c_void_p)
k.EnumResourceTypesW.argtypes = [W.HMODULE, ENUMTYPE, ctypes.c_void_p]
k.EnumResourceNamesW.argtypes = [W.HMODULE, ctypes.c_void_p, ENUMNAME, ctypes.c_void_p]
k.EnumResourceLanguagesW.argtypes = [W.HMODULE, ctypes.c_void_p, ctypes.c_void_p, ENUMLANG, ctypes.c_void_p]

def _id(p):
    return p if p < 0x10000 else ctypes.wstring_at(p)

def _ptr(x):
    return ctypes.c_void_p(x) if isinstance(x, int) else ctypes.c_wchar_p(x)

def read_all(path):
    """{(type, name): (lang, bytes)}"""
    h = k.LoadLibraryExW(path, None, 0x2 | 0x20)  # AS_DATAFILE | AS_IMAGE_RESOURCE
    if not h:
        raise OSError(ctypes.get_last_error())
    out, types = {}, []
    k.EnumResourceTypesW(h, ENUMTYPE(lambda m, t, l: types.append(_id(t)) or True), None)
    for t in types:
        names = []
        k.EnumResourceNamesW(h, _ptr(t), ENUMNAME(lambda m, tt, n, l: names.append(_id(n)) or True), None)
        for n in names:
            langs = []
            k.EnumResourceLanguagesW(h, _ptr(t), _ptr(n), ENUMLANG(lambda m, tt, nn, lg, l: langs.append(lg) or True), None)
            r = k.FindResourceW(h, _ptr(n), _ptr(t))
            sz = k.SizeofResource(h, r)
            data = ctypes.string_at(k.LockResource(k.LoadResource(h, r)), sz)
            out[(t, n)] = (langs[0] if langs else 0, data)
    k.FreeLibrary(h)
    return out

def write(path, items):
    """items: {(type, name): (lang, bytes)} -- заменить данные этих ресурсов"""
    hu = k.BeginUpdateResourceW(path, False)
    if not hu:
        raise OSError(ctypes.get_last_error())
    for (t, n), (lang, data) in items.items():
        buf = ctypes.create_string_buffer(data, len(data))
        if not k.UpdateResourceW(hu, _ptr(t), _ptr(n), lang, buf, len(data)):
            raise OSError(ctypes.get_last_error(), (t, n))
    if not k.EndUpdateResourceW(hu, False):
        raise OSError(ctypes.get_last_error())

if __name__ == '__main__':
    res = read_all(sys.argv[1])
    from collections import Counter
    c = Counter(t for t, n in res)
    for t, cnt in c.items():
        ex = [n for tt, n in res if tt == t][:6]
        print(t, cnt, ex, sum(len(res[(t, n)][1]) for tt, n in res if tt == t))
