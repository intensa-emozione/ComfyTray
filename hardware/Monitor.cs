using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Security.Principal;
using System.Threading;
using System.Windows.Forms;
using Microsoft.Win32;
using LibreHardwareMonitor.Hardware;

internal sealed class MonitorWindow : Form
{
    const string Key = @"HKEY_CURRENT_USER\Software\ComfyTray\Monitor";
    static readonly bool Admin = new WindowsPrincipal(WindowsIdentity.GetCurrent()).IsInRole(WindowsBuiltInRole.Administrator);
    readonly ComboBox gpu = new ComboBox();
    readonly ListView list = new ListView();
    readonly Label footer = new Label();
    readonly Dictionary<string, NumericUpDown> limits = new Dictionary<string, NumericUpDown>();
    readonly ManualResetEvent stop = new ManualResetEvent(false);
    volatile string selected = Registry.GetValue(Key, "GPU", "") as string ?? "";
    string[] ids = new string[0];

    class Row
    {
        public string Name, Text, Metric;
        public double Value;
        public Row(string name, string text, string metric, double value)
        {
            Name = name; Text = text; Metric = metric; Value = value;
        }
    }

    static bool IsGpu(IHardware h)
    {
        return h.HardwareType == HardwareType.GpuNvidia || h.HardwareType == HardwareType.GpuAmd || h.HardwareType == HardwareType.GpuIntel;
    }

    static double? Value(IHardware h, SensorType type, params string[] names)
    {
        foreach (string name in names)
            foreach (ISensor sensor in h.Sensors)
                if (sensor.SensorType == type && sensor.Name == name && sensor.Value.HasValue && sensor.Value.Value >= 0 && !float.IsInfinity(sensor.Value.Value))
                    return sensor.Value.Value;
        return null;
    }

    static void Memory(List<Row> rows, IHardware h, bool video)
    {
        var type = video ? SensorType.SmallData : SensorType.Data;
        double? used = video ? Value(h,type,"GPU Memory Used","D3D Dedicated Memory Used") : Value(h,type,"Memory Used");
        double? free = video ? Value(h,type,"GPU Memory Free") : Value(h,type,"Memory Available");
        double? total = video ? Value(h,type,"GPU Memory Total") : null;
        if (!used.HasValue) return;
        total = total ?? (used + free);
        double unit = video ? 1024 : 1;
        string text = (used.Value / unit).ToString("0.00");
        double percent = -1;
        if (total > 0 && total >= used)
        {
            text += " из " + (total.Value / unit).ToString("0.00");
            percent = 100 * used.Value / total.Value;
        }
        rows.Add(new Row(video ? "Видеопамять" : "Оперативная память", text + " ГиБ", video ? "VRAM" : "RAM", percent));
    }

    static void Read(List<Row> rows, IHardware h, bool chosen)
    {
        try { h.Update(); } catch { return; }
        bool cpu = h.HardwareType == HardwareType.Cpu;
        if (cpu || chosen)
        {
            string label = cpu ? "CPU" : "GPU";
            var load = cpu ? Value(h,SensorType.Load,"CPU Total") : Value(h,SensorType.Load,"GPU Core","D3D 3D","GPU D3D 3D");
            if (load <= 100) rows.Add(new Row("Загрузка " + label, load.Value.ToString("0") + " %", label+" %", load.Value));
            var temp = cpu ? Value(h,SensorType.Temperature,"CPU Package","Core (Tctl/Tdie)","Core (Tdie)","Core Max") : Value(h,SensorType.Temperature,"GPU Core","GPU Hot Spot");
            if (temp > 0 && temp <= 125) rows.Add(new Row("Температура " + label, temp.Value.ToString("0") + " °C", label+" °C", temp.Value));
            if (chosen) Memory(rows,h,true);
        }
        if (h.HardwareType == HardwareType.Memory && h.Identifier.ToString() == "/ram") Memory(rows,h,false);
        if (h.HardwareType == HardwareType.Storage)
        {
            var temp = Value(h,SensorType.Temperature,"Temperature","Composite Temperature","Drive Temperature","Temperature #1");
            if (temp > 0 && temp <= 125) rows.Add(new Row(h.Name, temp.Value.ToString("0") + " °C", "Диск °C", temp.Value));
        }
        foreach (ISensor s in h.Sensors)
            if (s.SensorType == SensorType.Fan && s.Value >= 0 && s.Value <= 30000)
                rows.Add(new Row((chosen ? "GPU" : h.Name) + " · " + s.Name, s.Value.Value.ToString("0") + " об/мин", "", 0));
        foreach (var child in h.SubHardware) Read(rows,child,false);
    }

    static Computer Open()
    {
        var pc = new Computer { IsCpuEnabled=true, IsGpuEnabled=true, IsMemoryEnabled=true, IsStorageEnabled=Admin, IsMotherboardEnabled=Admin };
        pc.Open();
        return pc;
    }

    void Poll()
    {
        Computer pc = null;
        try
        {
            pc = Open();
            while (!stop.WaitOne(0))
            {
                var devices = pc.Hardware.ToArray();
                var cards = devices.Where(IsGpu).ToArray();
                string choice = selected;
                var active = cards.FirstOrDefault(c => c.Identifier.ToString() == choice) ??
                    cards.FirstOrDefault(c => c.HardwareType == HardwareType.GpuNvidia) ?? cards.FirstOrDefault();
                var rows = new List<Row>();
                foreach (var h in devices)
                    if (!IsGpu(h) || h == active) Read(rows,h,h == active);
                var names = cards.Select(c => c.Name).ToArray();
                var keys = cards.Select(c => c.Identifier.ToString()).ToArray();
                if (stop.WaitOne(0)) break;
                BeginInvoke((Action)(() => {
                    if (choice != selected) return;
                    if (!ids.SequenceEqual(keys) || gpu.Items.Count == 0)
                    {
                        ids = keys;
                        gpu.Items.Clear();
                        gpu.Items.AddRange(names);
                        gpu.SelectedIndex = Array.IndexOf(cards,active);
                        gpu.Enabled = cards.Length > 0;
                    }
                    Render(rows);
                }));
                if (stop.WaitOne(2000)) break;
            }
        }
        catch (Exception ex)
        {
            if (!stop.WaitOne(0)) BeginInvoke((Action)(() => footer.Text = ex.Message));
        }
        finally { if (pc != null) pc.Close(); }
    }

    void Render(List<Row> rows)
    {
        if (!rows.Any(r => r.Metric == ""))
            rows.Add(new Row("Обороты вентиляторов", "Нет данных", "", 0));
        if (!rows.Any(r => r.Metric == "Диск °C"))
            rows.Add(new Row("Температура диска", Admin ? "Нет данных" : "Расширенный режим", "", 0));
        list.BeginUpdate();
        list.Items.Clear();
        int warnings = 0;
        foreach (var row in rows)
        {
            var item = list.Items.Add(row.Name);
            item.SubItems.Add(row.Text);
            NumericUpDown limit;
            if (limits.TryGetValue(row.Metric,out limit) && row.Value >= (double)limit.Value)
            {
                item.ForeColor = Color.Firebrick;
                item.SubItems.Add("Порог");
                warnings++;
            }
        }
        list.EndUpdate();
        footer.Text = (warnings == 0 ? "Обновлено в " + DateTime.Now.ToString("HH:mm:ss") : "Достигнут порог · " + warnings)
            + (Admin ? "    ·    Только доступные датчики" : "    ·    Для SSD и платы нужен расширенный режим");
    }

    void Limit(string key, int initial, int x, int y)
    {
        var input = new NumericUpDown { Minimum=1, Maximum=key.EndsWith("°C") ? 125 : 100, Bounds=new Rectangle(x+103,y,75,30) };
        int saved;
        if (!int.TryParse(Convert.ToString(Registry.GetValue(Key,key,initial)),out saved) || saved < 1 || saved > input.Maximum) saved = initial;
        input.Value = saved;
        input.ValueChanged += delegate { Registry.SetValue(Key,key,(int)input.Value); };
        limits.Add(key,input);
        Controls.Add(new Label { Text=key, Bounds=new Rectangle(x,y+3,100,26) });
        Controls.Add(input);
    }

    MonitorWindow()
    {
        Text = "ComfyTray 3.9 · Мониторинг";
        Font = new Font("Segoe UI",10);
        BackColor = Color.White;
        ClientSize = new Size(690,600);
        FormBorderStyle = FormBorderStyle.FixedDialog;
        MaximizeBox = false;
        StartPosition = FormStartPosition.CenterScreen;
        Controls.Add(new Label { Text="Видеокарта", Bounds=new Rectangle(22,23,105,30) });
        gpu.Bounds = new Rectangle(135,19,532,32);
        gpu.DropDownStyle = ComboBoxStyle.DropDownList;
        gpu.SelectionChangeCommitted += delegate {
            if (gpu.SelectedIndex < 0) return;
            selected = ids[gpu.SelectedIndex];
            Registry.SetValue(Key,"GPU",selected);
            list.Items.Clear();
            footer.Text = "Обновление…";
        };
        Controls.Add(gpu);
        list.Bounds = new Rectangle(22,65,645,280);
        list.View = View.Details;
        list.FullRowSelect = true;
        list.HeaderStyle = ColumnHeaderStyle.Nonclickable;
        list.Columns.Add("Датчик",336);
        list.Columns.Add("Сейчас",200);
        list.Columns.Add("",82);
        Controls.Add(list);
        Controls.Add(new Label { Text="Пороги предупреждений", Font=new Font(Font,FontStyle.Bold), Bounds=new Rectangle(22,362,420,30) });
        string[] labels = { "CPU °C","GPU °C","Диск °C","CPU %","GPU %","RAM","VRAM" };
        int[] values = {90,90,70,95,95,90,90};
        for (int i=0;i<labels.Length;i++) Limit(labels[i],values[i],22+(i%3)*218,397+(i/3)*40);
        Controls.Add(new Label {Text="RAM и VRAM — доля занятой памяти в %",Bounds=new Rectangle(240,480,425,32)});
        footer.Bounds = new Rectangle(22,515,652,30);
        footer.Text = "Чтение датчиков…";
        Controls.Add(footer);
        if (!Admin)
        {
            var elevated = new Button { Text="Расширенный режим…", Bounds=new Rectangle(22,548,240,36) };
            elevated.Click += delegate {
                try {
                    Process.Start(new ProcessStartInfo(Application.ExecutablePath) { UseShellExecute=true, Verb="runas" });
                    Close();
                } catch (System.ComponentModel.Win32Exception) { footer.Text="Расширенный режим не запущен"; }
            };
            Controls.Add(elevated);
        }
        var done = new Button { Text="Закрыть", Bounds=new Rectangle(530,548,137,36) };
        done.Click += delegate { Close(); };
        Controls.Add(done);
        CancelButton = done;
        Shown += delegate { new Thread(Poll) { IsBackground=false }.Start(); };
        FormClosing += delegate { stop.Set(); };
    }

    [STAThread]
    static void Main(string[] args)
    {
        if (args.Length == 1 && args[0] == "--probe")
        {
            Console.SetOut(new StreamWriter(Console.OpenStandardOutput(), new System.Text.UTF8Encoding(false)) { AutoFlush=true });
            var pc = Open();
            try {
                for (int pass=0;pass<2;pass++) {
                    var rows = new List<Row>();
                    foreach (var h in pc.Hardware) {
                        Read(rows,h,IsGpu(h));
                        if (pass == 1) Console.WriteLine(h.Identifier + " " + h.Name);
                    }
                    if (pass == 1) foreach (var row in rows) Console.WriteLine(row.Name+" "+row.Text);
                    else Thread.Sleep(1200);
                }
            } finally { pc.Close(); }
            return;
        }
        Application.EnableVisualStyles();
        Application.Run(new MonitorWindow());
    }
}
