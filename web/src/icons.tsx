import {
  Globe, AppWindow, Link2, Link as LinkIcon, Home, Search, Plus, X, Sun, Moon, User, LogOut,
  Copy, ExternalLink, Pencil, Trash2, MoreHorizontal, ChevronRight, ChevronDown, ChevronLeft, Star,
  Folder, FolderPlus, Tag, FileText, Bookmark, Play, Music, Image, Cloud, Key, Shield, Activity,
  Container, HardDrive, Mail, Map, Book, Calendar, ShoppingBag, MessageCircle, Github, Gitlab,
  Youtube, Twitter, Slack, Tv, Film, Download, Cpu, Sparkles, Landmark, Utensils, Database, Server,
  Terminal, Code, Settings, Box, Layers, Zap, Heart, Eye, Share2, LayoutGrid, Check, CornerDownLeft,
  ArrowUp, ArrowDown, Hash, Users, Archive, ArchiveRestore, BookOpen, Upload
} from 'lucide-react'
import type { LucideIcon } from 'lucide-react'

export const ICON_MAP: Record<string, LucideIcon> = {
  globe: Globe, app: AppWindow, link: Link2, home: Home, search: Search, plus: Plus, x: X,
  sun: Sun, moon: Moon, user: User, logout: LogOut, copy: Copy, external: ExternalLink,
  edit: Pencil, trash: Trash2, more: MoreHorizontal, chevron: ChevronRight, chevrondown: ChevronDown,
  chevronleft: ChevronLeft, star: Star, folder: Folder, folderplus: FolderPlus, tag: Tag,
  note: FileText, bookmark: Bookmark, play: Play, music: Music, image: Image, cloud: Cloud,
  key: Key, shield: Shield, activity: Activity, container: Container, harddrive: HardDrive,
  mail: Mail, map: Map, book: Book, calendar: Calendar, shop: ShoppingBag, chat: MessageCircle,
  github: Github, gitlab: Gitlab, youtube: Youtube, twitter: Twitter, slack: Slack, tv: Tv,
  film: Film, download: Download, cpu: Cpu, sparkles: Sparkles, landmark: Landmark, food: Utensils,
  database: Database, server: Server, terminal: Terminal, code: Code, settings: Settings, box: Box,
  layers: Layers, zap: Zap, heart: Heart, eye: Eye, share: Share2, grid: LayoutGrid, check: Check,
  enter: CornerDownLeft, up: ArrowUp, down: ArrowDown, hash: Hash, linkicon: LinkIcon, users: Users,
  archive: Archive, unarchive: ArchiveRestore, bookopen: BookOpen, upload: Upload,
}

export const ICON_NAMES = Object.keys(ICON_MAP)

export function Icon({ name, size = 20 }: { name: string; size?: number }) {
  const key = (name || 'globe').toLowerCase()
  const C = ICON_MAP[key] || Globe
  return <C size={size} strokeWidth={1.9} />
}

export const COLOR_SWATCHES: { name: string; value: string }[] = []
