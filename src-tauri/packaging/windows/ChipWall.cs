// Motion Prompt #1-214 · MIT License (c) 2026 sadjjk
// https://motion.sadjjk.cn/api/v1/zh-Hans/e/1-214.txt
// WPF rendering of the workbench's tiltedTileMotion.ts for use before WebView2 is installed.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Runtime.Serialization.Json;
using System.Windows;
using System.Windows.Input;
using System.Windows.Media;

namespace Lynx.Setup {
    public sealed class WallMotion {
        public double width, height, pitch, rowGap, angle, cycle;
        public int[] rowSteps, rowOrder;
        public double[][] cursorPath;
        public string[][] light;
    }
    public sealed class ChipWall : FrameworkElement {
        readonly WallMotion spec;
        readonly List<DrawingGroup>[] rows;
        readonly Brush[] palette;
        readonly Stopwatch clock = new Stopwatch();
        readonly Geometry cursor = Geometry.Parse("M0,0 L0,17 4.5,13 7.5,19.5 10.5,18.2 7.6,11.8 13,11.8 Z");
        readonly Pen cursorPen = new Pen(Brushes.Black, 1.3) { LineJoin = PenLineJoin.Round };
        readonly Pen highlight = new Pen(Brushes.White, 2);
        readonly RotateTransform tilt;
        readonly double cos, sin;
        Window host;
        bool running, paused, realPointer, inside;
        Point pointer;
        double changedAt, initialPresence, resumeDemo;

        public ChipWall(string settingsFile, string[] chips, string[] vendors) {
            using (var stream = File.OpenRead(settingsFile))
                spec = (WallMotion)new DataContractJsonSerializer(typeof(WallMotion)).ReadObject(stream);
            rows = new List<DrawingGroup>[spec.rowSteps.Length];
            for (int i=0; i<rows.Length; i++) rows[i] = new List<DrawingGroup>();
            double density = VisualTreeHelper.GetDpi(this).PixelsPerDip;
            for (int i=0; i<chips.Length; i++)
                rows[spec.rowOrder[i % rows.Length]].Add(Label(chips[i], vendors[i], density));
            palette = new Brush[spec.light.Length];
            for (int i=0; i<palette.Length; i++) {
                palette[i] = new LinearGradientBrush((Color)ColorConverter.ConvertFromString(spec.light[i][0]),
                    (Color)ColorConverter.ConvertFromString(spec.light[i][1]), new Point(0,0), new Point(1,1));
                palette[i].Freeze();
            }
            tilt = new RotateTransform(spec.angle);
            cos = Math.Cos(spec.angle * Math.PI / 180); sin = Math.Sin(spec.angle * Math.PI / 180);
            ClipToBounds = true;
            paused = !SystemParameters.ClientAreaAnimation;
            Loaded += delegate { host = Window.GetWindow(this); host.StateChanged += HostStateChanged; UpdatePlayback(); };
            Unloaded += delegate { if (host != null) host.StateChanged -= HostStateChanged; host = null; UpdatePlayback(); };
            IsVisibleChanged += delegate { UpdatePlayback(); };
        }

        void HostStateChanged(object sender, EventArgs e) { UpdatePlayback(); }
        void UpdatePlayback() {
            bool play = !paused && IsVisible && host != null && host.WindowState != WindowState.Minimized;
            if (play == running) return;
            running = play;
            if (play) { clock.Start(); CompositionTarget.Rendering += Frame; }
            else { clock.Stop(); CompositionTarget.Rendering -= Frame; }
        }
        void Frame(object sender, EventArgs e) { InvalidateVisual(); }

        static DrawingGroup Label(string chip, string vendor, double density) {
            var group = new DrawingGroup();
            var accent = new Pen((Brush)new BrushConverter().ConvertFromString("#53736b"), 1);
            var ink = (Brush)new BrushConverter().ConvertFromString("#223734");
            using (var dc = group.Open()) {
                dc.DrawRoundedRectangle(null, accent, new Rect(-35,-20,12,12),2,2);
                dc.DrawRoundedRectangle(null, accent, new Rect(-32,-17,6,6),1,1);
                for (int k=3; k<=9; k+=3) {
                    dc.DrawLine(accent,new Point(-35+k,-22),new Point(-35+k,-20));
                    dc.DrawLine(accent,new Point(-35+k,-8),new Point(-35+k,-6));
                    dc.DrawLine(accent,new Point(-37,-20+k),new Point(-35,-20+k));
                    dc.DrawLine(accent,new Point(-23,-20+k),new Point(-21,-20+k));
                }
                DrawText(dc, chip, 13, FontWeights.SemiBold, ink, 10, density);
                DrawText(dc, vendor, 10, FontWeights.Normal, accent.Brush, 23, density);
            }
            group.Freeze(); return group;
        }
        static void DrawText(DrawingContext dc, string value, double size, FontWeight weight, Brush ink, double baseline, double density) {
            var face = new Typeface(new FontFamily("Microsoft YaHei UI, Segoe UI"), FontStyles.Normal, weight, FontStretches.Normal);
            var text = new FormattedText(value, CultureInfo.CurrentUICulture, FlowDirection.LeftToRight, face, size, ink, density);
            dc.PushTransform(new ScaleTransform(Math.Min(1, 75 / Math.Max(1, text.Width)), 1, -35, 0));
            dc.DrawText(text, new Point(-35, baseline - text.Baseline)); dc.Pop();
        }

        static double Clamp(double n) { return Math.Max(0, Math.Min(1,n)); }
        static double Ease(double t) { t=Clamp(t); return t<.5 ? 4*t*t*t : 1-Math.Pow(-2*t+2,3)/2; }
        static int Mod(int n, int len) { return ((n % len) + len) % len; }
        double Presence(double t) {
            return initialPresence + ((inside ? 1 : 0) - initialPresence) * Ease((t-changedAt)/(inside ? .6 : .7));
        }
        protected override void OnMouseMove(MouseEventArgs e) {
            base.OnMouseMove(e);
            if (paused) return;
            pointer = e.GetPosition(this);
            if (inside) return;
            double t = clock.Elapsed.TotalSeconds;
            initialPresence = realPointer ? Presence(t) : 0;
            changedAt=t; realPointer=true; inside=true;
        }
        protected override void OnMouseLeave(MouseEventArgs e) {
            base.OnMouseLeave(e);
            if (!inside) return;
            double t = clock.Elapsed.TotalSeconds;
            initialPresence=Presence(t); changedAt=t; inside=false;
            resumeDemo=Math.Ceiling((t+.7)/spec.cycle)*spec.cycle;
        }
        Point Demo(double t, out double presence) {
            double phase = t % spec.cycle;
            var path = spec.cursorPath;
            int i=0;
            while (i+1<path.Length && path[i+1][0]<=phase) i++;
            var a=path[i]; var b=path[Math.Min(i+1,path.Length-1)];
            double k = a==b ? 0 : Ease((phase-a[0])/(b[0]-a[0]));
            presence=Ease((phase-.4)/.6)*(1-Ease((phase-4.6)/.7));
            return new Point(ActualWidth/2+a[1]+(b[1]-a[1])*k-539.0/2,
                             ActualHeight/2+a[2]+(b[2]-a[2])*k-208.0/2);
        }
        protected override void OnRender(DrawingContext dc) {
            base.OnRender(dc);
            double w=ActualWidth, h=ActualHeight, t=clock.Elapsed.TotalSeconds, presence;
            if (w<=0 || h<=0) return;
            dc.DrawRectangle(Brushes.Transparent,null,new Rect(0,0,w,h));
            if (realPointer && !inside && t>=resumeDemo) realPointer=false;
            Point p = Demo(t,out presence);
            if (realPointer) { p=pointer; presence=Presence(t); }
            double px=p.X-w/2, py=p.Y-h/2, lx=px*cos+py*sin, ly=-px*sin+py*cos;
            double bounds=w/2+spec.width+h*Math.Abs(sin);
            dc.PushTransform(new TranslateTransform(w/2,h/2)); dc.PushTransform(tilt);
            var rect=new Rect(-spec.width/2,-spec.height/2,spec.width,spec.height);
            for (int r=0; r<rows.Length; r++) {
                if (rows[r].Count==0) continue;
                int steps=spec.rowSteps[r], dir=r%2==1 ? 1 : -1;
                double offset=dir*steps*spec.pitch*t/spec.cycle+presence*px*(.12+.07*r);
                double y=(r-2)*(spec.height+spec.rowGap);
                int first=(int)Math.Floor((-bounds-offset)/spec.pitch), last=(int)Math.Ceiling((bounds-offset)/spec.pitch);
                for (int i=first;i<=last;i++) {
                    double x=i*spec.pitch+offset, dx=(lx-x)/60, dy=(ly-y)/40;
                    double hover=presence*Clamp(1-Math.Sqrt(dx*dx+dy*dy)), scale=1+.08*hover;
                    dc.PushTransform(new MatrixTransform(scale,0,0,scale,x,y));
                    dc.PushOpacity(.55+.45*hover);
                    dc.DrawRoundedRectangle(palette[(r*2+Mod(i,steps))%palette.Length],null,rect,9,9); dc.Pop();
                    if (hover>.02) { dc.PushOpacity(hover); dc.DrawRoundedRectangle(null,highlight,rect,9,9); dc.Pop(); }
                    dc.DrawDrawing(rows[r][Mod(i,rows[r].Count)]); dc.Pop();
                }
            }
            dc.Pop(); dc.Pop();
            if (!realPointer && presence>0) {
                dc.PushTransform(new TranslateTransform(p.X,p.Y)); dc.DrawGeometry(Brushes.White,cursorPen,cursor); dc.Pop();
            }
        }
    }
}
