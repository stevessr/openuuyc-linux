package org.openuuyc.pico.uu

import java.nio.ByteBuffer
import java.nio.ByteOrder

/** Unordered/lossy media channel: one bounded frame, no stale-frame queue. */
internal class UuStereoFrames {
    data class Frame(val generation: Int,val id: Long,val predictedTime: Long,val width: Int,val height: Int,val codec: Int,val keyframe: Boolean,val views: FloatArray,val bytes: ByteArray,val receivedAtMs:Long?=null)
    companion object {const val CHANNEL="OPENUUYC_VR_VIDEO_V1";const val HEADER=136;const val CHUNK=48000;const val MAX=4*1024*1024}
    private var assembling: Frame?=null
    /** Reused per packet; a frame only copies it when the frame starts. */
    private val scratch=FloatArray(22)
    private var fragments=BooleanArray(0)
    private var received=0
    private var highest=0L
    private var generation=0
    private var started=0L
    var needsKeyframe=true;private set
    fun reset() {assembling=null;fragments=BooleanArray(0);received=0;highest=0;generation=0;needsKeyframe=true}
    fun lost() {assembling=null;needsKeyframe=true}
    fun accept(packet: ByteArray,nowMs: Long): Frame? {
        require(nowMs>=0)
        require(packet.size in HEADER+1..HEADER+CHUNK)
        val b=ByteBuffer.wrap(packet).order(ByteOrder.LITTLE_ENDIAN)
        require(b.int==0x5356554f && b.short.toInt()==1)
        val flags=b.short.toInt();require(flags in 0..1)
        val gen=b.int;val id=b.long;val time=b.long
        val width=b.short.toInt() and 65535;val height=b.short.toInt() and 65535;val codec=b.get().toInt()
        require(b.get()==0.toByte() && b.get()==0.toByte() && b.get()==0.toByte())
        val total=b.int;val offset=b.int;val count=b.int
        require(gen>0 && id>0 && time>0 && codec in 1..2 && width in 128..8192 && width%4==0 && height in 64..4096 && height%2==0)
        require(total in 1..MAX && offset>=0 && offset<total && offset%CHUNK==0 && count==minOf(CHUNK,total-offset) && packet.size==HEADER+count)
        // Pose validation runs once per packet (dozens per frame), so read into
        // the reusable scratch array and validate with plain loops: no per-packet
        // FloatArray, list or IntRange allocation on the receive hot path.
        for(i in 0..21) scratch[i]=b.float
        for(base in 0..11 step 11) {
            for(i in 0..10) require(scratch[base+i].isFinite())
            require(kotlin.math.abs(scratch[base])<=1000 && kotlin.math.abs(scratch[base+1])<=1000 && kotlin.math.abs(scratch[base+2])<=1000)
            var norm=0.0
            for(i in 3..6) {val v=scratch[base+i].toDouble();norm+=v*v}
            require(norm in 0.98..1.02)
            for(i in 7..10) require(kotlin.math.abs(scratch[base+i])<1.56)
            require(scratch[base+8]-scratch[base+7]>0.05 && scratch[base+9]-scratch[base+10]>0.05)
        }
        if(gen!=generation) {require(gen>generation);reset();generation=gen}
        if(id<highest || (id==highest && assembling==null)) return null
        if(assembling!=null && (id!=highest || nowMs-started>120)) lost()
        if(id>highest || assembling==null) {
            if(highest!=0L && id!=highest+1) needsKeyframe=true
            highest=id;started=nowMs
            assembling=Frame(gen,id,time,width,height,codec,flags==1,scratch.copyOf(),ByteArray(total),nowMs);fragments=BooleanArray((total+CHUNK-1)/CHUNK);received=0
        }
        val frame=checkNotNull(assembling)
        require(frame.bytes.size==total && frame.width==width && frame.height==height && frame.codec==codec && frame.keyframe==(flags==1) && frame.predictedTime==time && frame.views.contentEquals(scratch))
        val index=offset/CHUNK
        if(!fragments[index]) {b.get(frame.bytes,offset,count);fragments[index]=true;received++}
        if(received!=fragments.size) return null
        assembling=null
        if(needsKeyframe && !frame.keyframe) return null
        if(frame.keyframe) needsKeyframe=false
        return frame
    }
}
