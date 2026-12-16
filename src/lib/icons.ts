import {
  House, MessageSquare, Command, Activity, Zap, Clipboard, Workflow, Puzzle, Settings, Lock, Moon, Scan,
  Monitor, Settings2, Terminal, Folder, Download, Info, RefreshCw, RotateCcw, Trash2, PackageX, Newspaper,
  Search, Book, Globe, Link, Play, Star, Pin, PinOff, Copy, X, Plus, Pencil, Send, Cpu, MemoryStick, Gpu,
  BatteryMedium, BatteryCharging, HardDrive, Network, AppWindow, Clock, Bot, Sparkles, GripVertical, ChevronUp,
  ChevronDown, PanelLeftClose, PanelLeftOpen, Eye, EyeOff, Pause, Check, CircleAlert, FileDown, KeyRound,
  PlugZap, Maximize2, Minimize2, Thermometer, ArrowDown, ArrowUp, Gauge, BellRing, Calendar, Timer, Sun,
  Palette, Database, Rocket, Ellipsis, Square, ExternalLink, FolderOpen, Code, Music, Camera, Mail, Power,
  Wifi, Package, Keyboard, Undo2, LayoutGrid, Bookmark, Bluetooth, File, FileText, ArrowLeft, CornerDownLeft, SquareTerminal,
  Inbox, Image, Film, SkipBack, SkipForward, Cable, WifiOff, ChevronLeft, ChevronRight, Plug, Wrench, Hammer, BellOff, CircleCheck, Upload,
  Share2, Smartphone, Tablet, Laptop, Server, Radar, ShieldCheck, Ban, MessageSquareText, FolderUp, LoaderCircle, SendHorizontal, CircleX, Router,
  MonitorSmartphone, QrCode, Unplug, Headset, Layers, Video, Hand, MonitorUp, ShieldAlert, MessageCircleQuestion, ListChecks,
} from "@lucide/svelte";

const ICONS: Record<string, any> = {
  House, MessageSquare, Command, Activity, Zap, Clipboard, Workflow, Puzzle, Settings, Lock, Moon, Scan,
  Monitor, Settings2, Terminal, Folder, Download, Info, RefreshCw, RotateCcw, Trash2, PackageX, Newspaper,
  Search, Book, Globe, Link, Play, Star, Pin, PinOff, Copy, X, Plus, Pencil, Send, Cpu, MemoryStick, Gpu,
  BatteryMedium, BatteryCharging, HardDrive, Network, AppWindow, Clock, Bot, Sparkles, GripVertical, ChevronUp,
  ChevronDown, PanelLeftClose, PanelLeftOpen, Eye, EyeOff, Pause, Check, CircleAlert, FileDown, KeyRound,
  PlugZap, Maximize2, Minimize2, Thermometer, ArrowDown, ArrowUp, Gauge, BellRing, Calendar, Timer, Sun,
  Palette, Database, Rocket, Ellipsis, Square, ExternalLink, FolderOpen, Code, Music, Camera, Mail, Power,
  Wifi, Package, Keyboard, Undo2, LayoutGrid, Bookmark, Bluetooth, File, FileText, ArrowLeft, CornerDownLeft, SquareTerminal,
  Inbox, Image, Film, SkipBack, SkipForward, Cable, WifiOff, ChevronLeft, ChevronRight, Plug, Wrench, Hammer, BellOff, CircleCheck, Upload,
  Share2, Smartphone, Tablet, Laptop, Server, Radar, ShieldCheck, Ban, MessageSquareText, FolderUp, LoaderCircle, SendHorizontal, CircleX, Router,
  MonitorSmartphone, QrCode, Unplug, Headset, Layers, Video, Hand, MonitorUp, ShieldAlert, MessageCircleQuestion, ListChecks,
};

/** Icon names users can pick for their own actions. */
export const PICKABLE = [
  "zap", "terminal", "globe", "folder", "code", "music", "camera", "mail", "book", "bookmark", "rocket",
  "power", "lock", "moon", "sun", "wifi", "package", "keyboard", "monitor", "database", "calendar", "star",
];

export function iconFor(name: string | undefined | null): any {
  if (!name) return Zap;
  if (ICONS[name]) return ICONS[name];
  const pascal = name.replace(/(^|-)([a-z0-9])/g, (_, __, c: string) => c.toUpperCase());
  return ICONS[pascal] ?? Zap;
}
