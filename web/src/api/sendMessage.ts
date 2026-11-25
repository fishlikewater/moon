/**
 * 发送消息的统一路径：先逐个上传附件，再发送消息。
 *
 * 房间页与直聊页共用；失败时清理本次已上传但未绑定的附件。发送携带幂等键，
 * 同一逻辑请求重试时复用同一键，服务端只落一条消息、只启动一次运行。
 */

import type { Message } from "@moon/shared";

/** 附件上传只需文件的最小结构，测试可直接用普通对象。 */
export interface SendMessageFile {
  name: string;
  size: number;
  type?: string;
}

export interface SendMessageDeps<
  F extends SendMessageFile = SendMessageFile,
> {
  upload: (roomId: number, file: F) => Promise<{ id: number }>;
  send: (
    roomId: number,
    content: string,
    attachmentIds: number[],
    replyToId: number | null,
    idempotencyKey: string | null,
  ) => Promise<{ userMessage: Message; idempotentReplay?: boolean }>;
  remove: (attachmentId: number) => Promise<void>;
}

export interface SendMessageOptions {
  replyToId?: number | null;
  idempotencyKey?: string | null;
}

/** 请求签名：内容、回复目标与附件清单决定「是否同一次发送」。 */
export function sendSignature(
  content: string,
  files: readonly SendMessageFile[],
  replyToId: number | null,
): string {
  return JSON.stringify({
    content,
    replyToId,
    files: files.map((file) => ({ name: file.name, size: file.size })),
  });
}

/** 生成幂等键；优先使用浏览器原生 UUID。 */
export function randomSendKey(): string {
  const cryptoApi = globalThis.crypto;
  if (cryptoApi && typeof cryptoApi.randomUUID === "function") {
    return cryptoApi.randomUUID();
  }
  return `send-${Date.now()}-${Math.random().toString(36).slice(2)}`;
}

/**
 * 发送幂等键跟踪：同一签名复用同一个键，成功后清除。
 *
 * 失败时保留键，让用户再次点击发送等同于重试同一次请求；修改内容、附件或
 * 回复目标会得到新键，视为新的发送。
 */
export class SendKeyTracker {
  private pending: { signature: string; key: string } | null = null;

  keyFor(signature: string, generate: () => string = randomSendKey): string {
    if (this.pending !== null && this.pending.signature === signature) {
      return this.pending.key;
    }
    const key = generate();
    this.pending = { signature, key };
    return key;
  }

  clear(): void {
    this.pending = null;
  }
}

/**
 * 先逐个上传附件，再发送消息（附件 id 绑定到消息）。
 *
 * 任一步失败都会删除本次已上传但未绑定的附件，避免孤儿文件；幂等重放
 * 不会绑定本次重传的附件，同样清理。删除失败不覆盖原始错误。
 */
export async function uploadAndSendMessage<F extends SendMessageFile>(
  deps: SendMessageDeps<F>,
  roomId: number,
  content: string,
  files: readonly F[],
  options: SendMessageOptions = {},
): Promise<Message> {
  const uploadedIds: number[] = [];
  try {
    for (const file of files) {
      uploadedIds.push((await deps.upload(roomId, file)).id);
    }
    const { userMessage, idempotentReplay } = await deps.send(
      roomId,
      content,
      uploadedIds,
      options.replyToId ?? null,
      options.idempotencyKey ?? null,
    );
    if (idempotentReplay === true && uploadedIds.length > 0) {
      await Promise.allSettled(uploadedIds.map((id) => deps.remove(id)));
    }
    return userMessage;
  } catch (cause) {
    await Promise.allSettled(uploadedIds.map((id) => deps.remove(id)));
    throw cause;
  }
}
