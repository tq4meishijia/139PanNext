import { describe, expect, it } from 'vitest';
import type { DownloadTask, TransferTask, TransferStatus, DownloadStatus } from '../types/api';
import { summarizeTransferProgress } from './transferProgress';

function up(id: string, status: TransferStatus, total: number, done: number): TransferTask {
  return {
    id,
    kind: 'upload',
    name: `${id}.bin`,
    localPath: `C:/tmp/${id}.bin`,
    remotePath: `/云盘/${id}.bin`,
    totalBytes: total,
    transferredBytes: done,
    status,
    error: null,
    speedBps: 0,
    createdAt: 1,
    updatedAt: 1,
  };
}

function dl(
  gid: string,
  status: DownloadStatus,
  total: number,
  completed: number,
  progress = total > 0 ? completed / total : 0,
): DownloadTask {
  return {
    gid,
    name: `${gid}.bin`,
    status,
    progress,
    totalBytes: total,
    completedBytes: completed,
    speedBps: 0,
    dir: 'D:/Downloads',
    out: `${gid}.bin`,
    sourceKind: 'url',
    remotePath: null,
    createdAt: 1,
  };
}

describe('summarizeTransferProgress — 状态栏合并进度（与任务栏同口径）', () => {
  it('空闲：无任务时 label 为 null', () => {
    const s = summarizeTransferProgress([], []);
    expect(s).toEqual({
      activeUploads: 0,
      activeDownloads: 0,
      pausedCount: 0,
      activeCount: 0,
      percent: null,
      label: null,
    });
  });

  it('单任务上传：百分比与服务端一致（向下取整）', () => {
    const s = summarizeTransferProgress([up('a', 'running', 300, 100)], []);
    expect(s.activeUploads).toBe(1);
    expect(s.activeDownloads).toBe(0);
    expect(s.percent).toBe(33);
    expect(s.label).toBe('传输：上传 1 · 总进度 33%');
  });

  it('多任务上传按总字节合并，排队任务也计入', () => {
    const s = summarizeTransferProgress(
      [up('a', 'running', 1000, 1000), up('b', 'queued', 3000, 0)],
      [],
    );
    expect(s.activeUploads).toBe(2);
    expect(s.percent).toBe(25);
    expect(s.label).toContain('总进度 25%');
  });

  it('纯下载：仅下载进行中也更新（旧实现冻结的场景）', () => {
    const s = summarizeTransferProgress([], [dl('d1', 'active', 1000, 500), dl('d2', 'waiting', 1000, 250)]);
    expect(s.activeUploads).toBe(0);
    expect(s.activeDownloads).toBe(2);
    expect(s.percent).toBe(37); // 750/2000 = 37.5 → 37
    expect(s.label).toBe('传输：下载 2 · 总进度 37%');
  });

  it('上传+下载混合：按总字节合并，而非只看上传或只看下载', () => {
    const s = summarizeTransferProgress(
      [up('u', 'running', 1000, 800)],
      [dl('d', 'active', 3000, 600)],
    );
    expect(s.activeUploads).toBe(1);
    expect(s.activeDownloads).toBe(1);
    expect(s.percent).toBe(35); // (800+600)/4000
    expect(s.label).toBe('传输：上传 1 · 下载 1 · 总进度 35%');
  });

  it('零总字节 / 未知大小：百分比为 null，不伪造 0% 或 100%', () => {
    const s = summarizeTransferProgress([up('u', 'running', 0, 0)], [dl('d', 'active', 0, 0, 0)]);
    expect(s.activeCount).toBe(2);
    expect(s.percent).toBeNull();
    expect(s.label).toBe('传输：上传 1 · 下载 1 · 计算进度中');
  });

  it('完成/失败/取消/移除的任务不计入进度（完成即清空）', () => {
    const s = summarizeTransferProgress(
      [up('u1', 'completed', 1000, 1000), up('u2', 'failed', 1000, 300), up('u3', 'canceled', 1000, 0)],
      [dl('d1', 'complete', 1000, 1000), dl('d2', 'error', 1000, 100), dl('d3', 'removed', 1000, 0)],
    );
    expect(s.activeCount).toBe(0);
    expect(s.pausedCount).toBe(0);
    expect(s.percent).toBeNull();
    expect(s.label).toBeNull();
  });

  it('仅暂停任务：显示暂停进度而非总进度', () => {
    const s = summarizeTransferProgress(
      [up('u', 'paused', 1000, 300)],
      [dl('d', 'paused', 1000, 500)],
    );
    expect(s.activeCount).toBe(0);
    expect(s.pausedCount).toBe(2);
    expect(s.percent).toBe(40); // (300+500)/2000
    expect(s.label).toBe('传输：已暂停 2 · 暂停进度 40%');
  });

  it('暂停与活动并存：活动优先，暂停任务只计入已暂停数量', () => {
    const s = summarizeTransferProgress(
      [up('u', 'running', 1000, 500)],
      [dl('d', 'paused', 1000, 200)],
    );
    expect(s.activeCount).toBe(1);
    expect(s.pausedCount).toBe(1);
    expect(s.label).toBe('传输：上传 1 · 已暂停 1 · 总进度 50%');
  });

  it('下载 completedBytes 缺失时回退到 progress*总字节；非法数值被钳制', () => {
    const s = summarizeTransferProgress([], [dl('d', 'active', 2000, 0, 0.25)]);
    expect(s.percent).toBe(25);
    // 超出总字节的已完成量不应把整体进度推过 100%
    const clamped = summarizeTransferProgress(
      [up('u', 'running', 1000, 5000)],
      [dl('d', 'active', 1000, 99999)],
    );
    expect(clamped.percent).toBe(100);
    // 负数字节被当作 0
    const negative = summarizeTransferProgress([up('u', 'running', -50, -10)], []);
    expect(negative.percent).toBeNull();
    expect(negative.label).toBe('传输：上传 1 · 计算进度中');
  });
});
