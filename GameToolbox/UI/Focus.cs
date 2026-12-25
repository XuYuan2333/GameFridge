using System.Windows;
using System.Windows.Media;

namespace GameToolbox.UI;

/// <summary>可被手柄 / 方向键聚焦的元素。</summary>
internal interface IFocusable
{
    FrameworkElement Element { get; }
    bool CanFocus { get; }
    void SetFocused(bool focused);
    void Activate();
    /// <summary>返回 true 表示该方向键由控件内部消耗（例如文本光标移动）。</summary>
    bool HandleDirection(PadAction action);
    /// <summary>返回 true 表示返回键由控件内部消耗（例如清空搜索框文字）。</summary>
    bool HandleBack();
}

/// <summary>控件在重建后仍能通过 Key 找回焦点（例如列表刷新后定位到同一个进程行）。</summary>
internal interface IFocusKeyed
{
    string FocusKey { get; }
}

internal sealed class FocusScope
{
    public Func<List<IFocusable>> Provider;
    public IFocusable? Current;
    public IFocusable? Preferred;

    public FocusScope(Func<List<IFocusable>> provider)
    {
        Provider = provider;
    }
}

/// <summary>
/// 空间（几何）焦点导航：按元素在窗口中的真实位置找「方向上最近」的可聚焦控件，
/// 页面布局怎么改都不需要手工维护焦点顺序表。支持 scope 栈（弹窗压在页面上）。
/// </summary>
internal sealed class FocusEngine
{
    private readonly FrameworkElement _root;
    private readonly List<FocusScope> _scopes = new();

    public event Action? Changed;

    public FocusEngine(FrameworkElement root)
    {
        _root = root;
    }

    public bool HasOverlay => _scopes.Count > 1;
    public IFocusable? Current => _scopes.Count > 0 ? _scopes[_scopes.Count - 1].Current : null;

    public void SetBaseScope(Func<List<IFocusable>> provider, bool focusFirst = true)
    {
        foreach (var s in _scopes)
        {
            if (s.Current != null) s.Current.SetFocused(false);
        }
        _scopes.Clear();
        var scope = new FocusScope(provider);
        _scopes.Add(scope);
        if (focusFirst) FocusFirst(scope);
        Changed?.Invoke();
    }

    public void PushScope(Func<List<IFocusable>> provider, IFocusable? preferred = null)
    {
        if (_scopes.Count > 0 && _scopes[_scopes.Count - 1].Current != null)
        {
            // 底层焦点视觉保留，返回时不用重新找
        }
        var scope = new FocusScope(provider) { Preferred = preferred };
        _scopes.Add(scope);
        if (preferred != null) MoveTo(scope, preferred);
        else FocusFirst(scope);
        Changed?.Invoke();
    }

    public void PopScope()
    {
        if (_scopes.Count <= 1) return;
        var top = _scopes[_scopes.Count - 1];
        if (top.Current != null) top.Current.SetFocused(false);
        _scopes.RemoveAt(_scopes.Count - 1);
        var cur = _scopes[_scopes.Count - 1].Current;
        if (cur != null && cur.CanFocus) cur.SetFocused(true);
        Changed?.Invoke();
    }

    /// <summary>当前 scope 的控件集合发生变化（例如列表刷新）后调用，尽量保留原焦点。</summary>
    public void Refresh()
    {
        if (_scopes.Count == 0) return;
        var scope = _scopes[_scopes.Count - 1];
        var items = Collect(scope);
        if (items.Count == 0)
        {
            if (scope.Current != null) { scope.Current.SetFocused(false); scope.Current = null; }
            Changed?.Invoke();
            return;
        }
        if (scope.Current != null && items.Contains(scope.Current) && scope.Current.CanFocus)
            return;

        IFocusable? target = null;
        // scope 刚创建时控件还没完成布局（ActualWidth=0）：等布局完成后的 Refresh 落到 preferred 上
        if (scope.Current == null && scope.Preferred != null && items.Contains(scope.Preferred))
            target = scope.Preferred;
        string? key = (scope.Current as IFocusKeyed)?.FocusKey;
        if (target == null && !string.IsNullOrEmpty(key))
        {
            foreach (var it in items)
            {
                if (it is IFocusKeyed k && k.FocusKey == key) { target = it; break; }
            }
        }
        // 其次找同类型控件，减少刷新后的焦点跳动
        if (target == null && scope.Current != null)
        {
            for (int i = 0; i < items.Count; i++)
            {
                if (items[i].GetType() == scope.Current.GetType()) { target = items[i]; break; }
            }
        }
        if (target == null) target = items[0];
        MoveTo(scope, target);
        Changed?.Invoke();
    }

    public void Focus(IFocusable? item)
    {
        if (item == null || _scopes.Count == 0) return;
        var scope = _scopes[_scopes.Count - 1];
        if (!item.CanFocus) return;
        MoveTo(scope, item);
        Changed?.Invoke();
    }

    public void MoveDirection(PadAction dir)
    {
        if (_scopes.Count == 0) return;
        var scope = _scopes[_scopes.Count - 1];

        if (scope.Current != null && scope.Current.HandleDirection(dir)) return;

        var items = Collect(scope);
        if (items.Count == 0) return;

        if (scope.Current == null || !items.Contains(scope.Current))
        {
            MoveTo(scope, items[0]);
            Changed?.Invoke();
            return;
        }

        Point cc = CenterOf(scope.Current.Element, out Rect cr);
        double dx = dir == PadAction.Left ? -1 : dir == PadAction.Right ? 1 : 0;
        double dy = dir == PadAction.Up ? -1 : dir == PadAction.Down ? 1 : 0;

        IFocusable? best = null;
        double bestScore = double.MaxValue;
        foreach (var it in items)
        {
            if (ReferenceEquals(it, scope.Current)) continue;
            Point c = CenterOf(it.Element, out Rect r);
            if (c.X < -1e8) continue;
            double vx = c.X - cc.X;
            double vy = c.Y - cc.Y;
            double primary = vx * dx + vy * dy;
            if (primary <= 4) continue;
            double cross = Math.Abs(dx != 0 ? vy : vx);
            double score = primary + cross * 2.4;
            bool overlap = dx != 0
                ? (r.Top < cr.Bottom - 2 && r.Bottom > cr.Top + 2)
                : (r.Left < cr.Right - 2 && r.Right > cr.Left + 2);
            if (overlap) score -= 36;
            if (score < bestScore)
            {
                bestScore = score;
                best = it;
            }
        }

        if (best != null)
        {
            MoveTo(scope, best);
            Changed?.Invoke();
        }
    }

    public void ActivateCurrent()
    {
        Current?.Activate();
    }

    public bool Back()
    {
        if (_scopes.Count == 0) return false;
        var scope = _scopes[_scopes.Count - 1];
        if (scope.Current != null && scope.Current.HandleBack()) return true;
        return false;
    }

    // ------------------------------------------------------------ 内部

    private static List<IFocusable> Collect(FocusScope scope)
    {
        var list = new List<IFocusable>();
        try
        {
            foreach (var it in scope.Provider())
            {
                if (it.CanFocus) list.Add(it);
            }
        }
        catch { }
        return list;
    }

    private void FocusFirst(FocusScope scope)
    {
        if (scope.Current != null) scope.Current.SetFocused(false);
        scope.Current = null;
        var items = Collect(scope);
        if (items.Count > 0) MoveTo(scope, items[0]);
    }

    private void MoveTo(FocusScope scope, IFocusable item)
    {
        if (ReferenceEquals(scope.Current, item)) return;
        if (scope.Current != null) scope.Current.SetFocused(false);
        scope.Current = item;
        item.SetFocused(true);
        try { item.Element.BringIntoView(); } catch { }
    }

    private Point CenterOf(FrameworkElement el, out Rect rect)
    {
        rect = Rect.Empty;
        try
        {
            if (!el.IsVisible || el.ActualWidth <= 0) return new Point(-1e9, -1e9);
            GeneralTransform t = el.TransformToAncestor(_root);
            Point tl = t.Transform(new Point(0, 0));
            Point br = t.Transform(new Point(el.ActualWidth, el.ActualHeight));
            Point c = t.Transform(new Point(el.ActualWidth / 2, el.ActualHeight / 2));
            rect = new Rect(tl, br);
            return c;
        }
        catch
        {
            return new Point(-1e9, -1e9);
        }
    }
}