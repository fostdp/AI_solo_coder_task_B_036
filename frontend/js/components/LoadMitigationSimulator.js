class LoadMitigationSimulator {
    constructor() {
        this.api = window.api;
        this.simulationCache = new Map();
        this.mpcStateHistory = new Map();
        this.currentSimulationId = null;
        this.autoRefreshInterval = null;
    }

    async simulateLoadReduction(turbineId, bladeId, durationMinutes = 60) {
        try {
            const endpoint = `/api/advanced/load-reduction/simulate/${turbineId}/${bladeId}?duration=${durationMinutes}`;
            const data = await this.api.get(endpoint);
            
            if (data && data.simulation_id) {
                this.cacheSimulation(data);
                this.currentSimulationId = data.simulation_id;
            }
            
            return data;
        } catch (error) {
            console.error('降载仿真失败:', error);
            return this.generateSimulatedResult(turbineId, bladeId);
        }
    }

    async getLoadComparison(turbineId, bladeId, section = 'root') {
        try {
            const endpoint = `/api/advanced/load-reduction/comparison/${turbineId}/${bladeId}/${section}`;
            return await this.api.get(endpoint);
        } catch (error) {
            console.error('获取载荷对比失败:', error);
            return this.generateSimulatedComparison(turbineId, bladeId, section);
        }
    }

    async getMPCState(turbineId, bladeId) {
        try {
            const endpoint = `/api/advanced/load-reduction/mpc-state/${turbineId}/${bladeId}`;
            const data = await this.api.get(endpoint);
            
            if (data) {
                this.cacheMPCState(turbineId, bladeId, data);
            }
            
            return data;
        } catch (error) {
            console.error('获取MPC状态失败:', error);
            return this.getCachedMPCState(turbineId, bladeId) || this.generateSimulatedMPCState();
        }
    }

    async getLoadDistribution(turbineId, bladeId) {
        try {
            const endpoint = `/api/advanced/load-reduction/distribution/${turbineId}/${bladeId}`;
            return await this.api.get(endpoint);
        } catch (error) {
            console.error('获取载荷分布失败:', error);
            return this.generateSimulatedDistribution();
        }
    }

    async optimizePitchControl(turbineId, windSpeed, rotorSpeed) {
        try {
            const endpoint = `/api/advanced/load-reduction/optimize-pitch/${turbineId}`;
            return await this.api.post(endpoint, {
                wind_speed: windSpeed,
                rotor_speed: rotorSpeed
            });
        } catch (error) {
            console.error('优化变桨控制失败:', error);
            return this.generateSimulatedPitchOptimization(windSpeed);
        }
    }

    async getFatigueLifeGain(turbineId, bladeId) {
        try {
            const endpoint = `/api/advanced/load-reduction/fatigue-gain/${turbineId}/${bladeId}`;
            return await this.api.get(endpoint);
        } catch (error) {
            console.error('获取疲劳寿命增益失败:', error);
            return this.generateSimulatedFatigueGain();
        }
    }

    async getRobustControlInfo(turbineId, bladeId) {
        try {
            const endpoint = `/api/advanced/load-reduction/robust-control/${turbineId}/${bladeId}`;
            return await this.api.get(endpoint);
        } catch (error) {
            console.error('获取鲁棒控制信息失败:', error);
            return this.generateSimulatedRobustControlInfo();
        }
    }

    cacheSimulation(simulation) {
        const key = `${simulation.turbine_id}:${simulation.blade_id}`;
        this.simulationCache.set(key, simulation);
    }

    getCachedSimulation(turbineId, bladeId) {
        const key = `${turbineId}:${bladeId}`;
        return this.simulationCache.get(key);
    }

    cacheMPCState(turbineId, bladeId, state) {
        const key = `${turbineId}:${bladeId}`;
        if (!this.mpcStateHistory.has(key)) {
            this.mpcStateHistory.set(key, []);
        }
        
        const history = this.mpcStateHistory.get(key);
        history.push({
            ...state,
            timestamp: new Date().toISOString()
        });
        
        if (history.length > 100) {
            history.shift();
        }
    }

    getCachedMPCState(turbineId, bladeId) {
        const key = `${turbineId}:${bladeId}`;
        const history = this.mpcStateHistory.get(key);
        if (history && history.length > 0) {
            return history[history.length - 1];
        }
        return null;
    }

    getMPCHistory(turbineId, bladeId, points = 50) {
        const key = `${turbineId}:${bladeId}`;
        const history = this.mpcStateHistory.get(key) || [];
        
        if (history.length === 0) {
            return this.generateSimulatedMPCHistory(points);
        }
        
        const startIdx = Math.max(0, history.length - points);
        return history.slice(startIdx);
    }

    renderLoadReductionCard(simulation, containerId) {
        const container = document.getElementById(containerId);
        if (!container || !simulation) return;

        const gain = simulation.fatigue_life_gain || {};
        const strategy = simulation.control_strategy || {};
        const isRobust = strategy.control_type && strategy.control_type.includes('Robust');

        container.innerHTML = `
            <div class="load-reduction-card">
                <div class="card-header">
                    <h3>主动降载控制仿真</h3>
                    <span class="badge ${isRobust ? 'badge-warning' : 'badge-success'}">
                        ${isRobust ? '鲁棒MPC' : '标准MPC'}
                    </span>
                </div>
                <div class="card-body">
                    <div class="reduction-gauges">
                        ${AdvancedFeaturesUtils.generateGaugeSVG(
                            gain.load_reduction_percentage || 20,
                            100,
                            40,
                            '载荷降低',
                            '%'
                        )}
                        ${AdvancedFeaturesUtils.generateGaugeSVG(
                            gain.life_extension_percentage || 10,
                            100,
                            30,
                            '寿命延长',
                            '%'
                        )}
                    </div>

                    <div class="load-comparison">
                        <h4>载荷对比</h4>
                        <div class="comparison-grid">
                            <div class="comparison-item before">
                                <span class="label">降载前</span>
                                <span class="value">
                                    ${simulation.before_reduction?.root_bending_moment?.toFixed(2) || '--'} kN·m
                                </span>
                            </div>
                            <div class="comparison-arrow">→</div>
                            <div class="comparison-item after">
                                <span class="label">降载后</span>
                                <span class="value">
                                    ${simulation.after_reduction?.root_bending_moment?.toFixed(2) || '--'} kN·m
                                </span>
                            </div>
                        </div>
                    </div>

                    <div class="control-strategy">
                        <h4>控制策略</h4>
                        <div class="strategy-info">
                            <div class="strategy-item">
                                <span class="label">算法类型</span>
                                <span class="value">${strategy.control_type || 'MPC'}</span>
                            </div>
                            <div class="strategy-item">
                                <span class="label">预测步长</span>
                                <span class="value">${strategy.mpc_prediction_horizon || 20} 步</span>
                            </div>
                            <div class="strategy-item">
                                <span class="label">控制步长</span>
                                <span class="value">${strategy.mpc_control_horizon || 5} 步</span>
                            </div>
                        </div>
                        <div class="pitch-angles">
                            <span class="label">最佳桨距角</span>
                            <div class="angles-row">
                                ${(strategy.blade_pitch_angles || [0, 0, 0]).map((angle, i) => `
                                    <div class="angle-item">
                                        <span class="blade-label">叶片 ${String.fromCharCode(65 + i)}</span>
                                        <span class="angle-value">${angle.toFixed(2)}°</span>
                                    </div>
                                `).join('')}
                            </div>
                        </div>
                    </div>

                    ${simulation.robust_control_info ? this.renderRobustControlInfo(simulation.robust_control_info) : ''}

                    <div class="constraints">
                        <h4>约束条件</h4>
                        <ul class="constraint-list">
                            ${(strategy.constraints || []).map(c => `<li>${c}</li>`).join('')}
                        </ul>
                    </div>

                    <div class="fatigue-gain-details">
                        <h4>疲劳寿命增益详情</h4>
                        <div class="gain-grid">
                            <div class="gain-item">
                                <span class="label">剩余寿命（前）</span>
                                <span class="value">${gain.remaining_life_before_hours?.toLocaleString() || '--'} 小时</span>
                            </div>
                            <div class="gain-item">
                                <span class="label">额外寿命</span>
                                <span class="value text-success">+${gain.additional_life_hours?.toLocaleString() || '--'} 小时</span>
                            </div>
                            <div class="gain-item">
                                <span class="label">损伤率（前）</span>
                                <span class="value">${gain.damage_rate_before?.toFixed(6) || '--'} /h</span>
                            </div>
                            <div class="gain-item">
                                <span class="label">损伤率（后）</span>
                                <span class="value text-success">${gain.damage_rate_after?.toFixed(6) || '--'} /h</span>
                            </div>
                        </div>
                    </div>

                    <div class="simulation-meta">
                        <span>仿真ID: ${simulation.simulation_id || '--'}</span>
                        <span>生成时间: ${AdvancedFeaturesUtils.formatTimestamp(simulation.timestamp)}</span>
                    </div>
                </div>
            </div>
        `;
    }

    renderRobustControlInfo(robustInfo) {
        if (!robustInfo) return '';

        const turbulenceLevel = robustInfo.turbulence_regime || 'medium';
        const turbulenceColors = {
            'low': 'text-success',
            'medium': 'text-warning',
            'high': 'text-danger'
        };

        return `
            <div class="robust-control-panel">
                <h4>鲁棒控制状态</h4>
                <div class="robust-info-grid">
                    <div class="robust-item">
                        <span class="label">湍流强度</span>
                        <span class="value ${turbulenceColors[turbulenceLevel] || ''}">
                            ${((robustInfo.turbulence_intensity || 0) * 100).toFixed(1)}% (${turbulenceLevel})
                        </span>
                    </div>
                    <div class="robust-item">
                        <span class="label">增益衰减</span>
                        <span class="value">${(robustInfo.gain_attenuation || 0) * 100}%</span>
                    </div>
                    <div class="robust-item">
                        <span class="label">约束软化</span>
                        <span class="value ${robustInfo.constraint_softening_enabled ? 'text-warning' : ''}">
                            ${robustInfo.constraint_softening_enabled ? '启用 ±2°' : '未启用'}
                        </span>
                    </div>
                    ${robustInfo.ema_alpha ? `
                        <div class="robust-item">
                            <span class="label">EMA滤波系数</span>
                            <span class="value">${robustInfo.ema_alpha}</span>
                        </div>
                    ` : ''}
                </div>
                ${robustInfo.control_smoothing ? `
                    <div class="smoothing-info">
                        <span>控制平滑: 历史权重 ${(robustInfo.control_smoothing.history_weight * 100).toFixed(0)}%</span>
                    </div>
                ` : ''}
            </div>
        `;
    }

    renderLoadDistributionChart(distribution, containerId) {
        const container = document.getElementById(containerId);
        if (!container) return;

        const before = distribution.before_reduction?.load_distribution || [];
        const after = distribution.after_reduction?.load_distribution || [];

        container.innerHTML = `
            <div class="load-distribution-chart">
                <h4>载荷沿程分布</h4>
                <canvas id="loadDistCanvas" width="600" height="250"></canvas>
                <div class="chart-legend">
                    <div class="legend-item">
                        <span class="legend-line" style="background-color: #ff6b6b"></span>
                        <span>降载前</span>
                    </div>
                    <div class="legend-item">
                        <span class="legend-line" style="background-color: #4ecdc4"></span>
                        <span>降载后</span>
                    </div>
                </div>
            </div>
        `;

        this.drawDistributionChart(before, after, 'loadDistCanvas');
    }

    drawDistributionChart(before, after, canvasId) {
        const canvas = document.getElementById(canvasId);
        if (!canvas) return;

        const ctx = canvas.getContext('2d');
        const width = canvas.width;
        const height = canvas.height;
        const padding = { top: 30, right: 20, bottom: 40, left: 60 };

        ctx.clearRect(0, 0, width, height);

        const chartWidth = width - padding.left - padding.right;
        const chartHeight = height - padding.top - padding.bottom;

        const maxMoment = Math.max(
            ...before.map(d => d.moment || 0),
            ...after.map(d => d.moment || 0),
            1
        );

        ctx.strokeStyle = '#333';
        ctx.lineWidth = 0.5;
        for (let i = 0; i <= 5; i++) {
            const y = padding.top + (chartHeight / 5) * i;
            ctx.beginPath();
            ctx.moveTo(padding.left, y);
            ctx.lineTo(width - padding.right, y);
            ctx.stroke();
            
            const value = (maxMoment / 5) * (5 - i);
            ctx.fillStyle = '#888';
            ctx.font = '11px Arial';
            ctx.textAlign = 'right';
            ctx.fillText(value.toFixed(1), padding.left - 5, y + 4);
        }

        ctx.fillStyle = '#888';
        ctx.textAlign = 'center';
        ctx.fillText('弯矩 (kN·m)', 25, height / 2);

        if (before.length > 1) {
            ctx.beginPath();
            ctx.strokeStyle = '#ff6b6b';
            ctx.lineWidth = 2;

            before.forEach((point, i) => {
                const x = padding.left + (chartWidth / (before.length - 1)) * i;
                const y = padding.top + chartHeight - (point.moment / maxMoment) * chartHeight;
                
                if (i === 0) ctx.moveTo(x, y);
                else ctx.lineTo(x, y);
            });
            ctx.stroke();
        }

        if (after.length > 1) {
            ctx.beginPath();
            ctx.strokeStyle = '#4ecdc4';
            ctx.lineWidth = 2;

            after.forEach((point, i) => {
                const x = padding.left + (chartWidth / (after.length - 1)) * i;
                const y = padding.top + chartHeight - (point.moment / maxMoment) * chartHeight;
                
                if (i === 0) ctx.moveTo(x, y);
                else ctx.lineTo(x, y);
            });
            ctx.stroke();
        }

        ctx.fillStyle = '#888';
        ctx.fillText('叶根', padding.left, height - 10);
        ctx.fillText('叶中', width / 2, height - 10);
        ctx.fillText('叶尖', width - padding.right, height - 10);
        ctx.fillText('沿叶展位置', width / 2, height - 5);
    }

    renderMPCTrend(history, containerId) {
        const container = document.getElementById(containerId);
        if (!container) return;

        container.innerHTML = `
            <div class="mpc-trend">
                <h4>MPC状态趋势</h4>
                <canvas id="mpcTrendCanvas" width="600" height="200"></canvas>
                <div class="trend-summary">
                    <span>控制步数: ${history.length}</span>
                    <span>平均桨距调整: ${this.calculateAveragePitchChange(history).toFixed(2)}°</span>
                </div>
            </div>
        `;

        this.drawMPCTrend(history, 'mpcTrendCanvas');
    }

    drawMPCTrend(history, canvasId) {
        const canvas = document.getElementById(canvasId);
        if (!canvas || history.length < 2) return;

        const ctx = canvas.getContext('2d');
        const width = canvas.width;
        const height = canvas.height;
        const padding = { top: 20, right: 20, bottom: 30, left: 50 };

        ctx.clearRect(0, 0, width, height);

        const chartWidth = width - padding.left - padding.right;
        const chartHeight = height - padding.top - padding.bottom;

        const allAngles = history.flatMap(h => h.pitch_angles || [0, 0, 0]);
        const maxAngle = Math.max(...allAngles, 10);
        const minAngle = Math.min(...allAngles, -10);
        const range = maxAngle - minAngle || 1;

        const colors = ['#ff6b6b', '#4ecdc4', '#45b7d1'];
        
        for (let blade = 0; blade < 3; blade++) {
            ctx.beginPath();
            ctx.strokeStyle = colors[blade];
            ctx.lineWidth = 2;

            history.forEach((point, i) => {
                const x = padding.left + (chartWidth / (history.length - 1)) * i;
                const angle = point.pitch_angles ? point.pitch_angles[blade] : 0;
                const y = padding.top + chartHeight - ((angle - minAngle) / range) * chartHeight;
                
                if (i === 0) ctx.moveTo(x, y);
                else ctx.lineTo(x, y);
            });
            ctx.stroke();
        }
    }

    calculateAveragePitchChange(history) {
        if (history.length < 2) return 0;
        
        let totalChange = 0;
        for (let i = 1; i < history.length; i++) {
            const prev = history[i - 1].pitch_angles || [0, 0, 0];
            const curr = history[i].pitch_angles || [0, 0, 0];
            for (let j = 0; j < 3; j++) {
                totalChange += Math.abs(curr[j] - prev[j]);
            }
        }
        
        return totalChange / (history.length - 1) / 3;
    }

    startAutoRefresh(turbineId, bladeId, intervalMs = 5000) {
        this.stopAutoRefresh();
        
        this.autoRefreshInterval = setInterval(async () => {
            await this.getMPCState(turbineId, bladeId);
        }, intervalMs);
    }

    stopAutoRefresh() {
        if (this.autoRefreshInterval) {
            clearInterval(this.autoRefreshInterval);
            this.autoRefreshInterval = null;
        }
    }

    generateSimulatedResult(turbineId, bladeId) {
        const reduction = 0.15 + Math.random() * 0.25;
        const baseMoment = 2000 + Math.random() * 1000;
        const afterMoment = baseMoment * (1 - reduction);
        
        return {
            simulation_id: `SIM-${Date.now()}`,
            turbine_id: turbineId,
            blade_id: bladeId,
            before_reduction: {
                root_bending_moment: baseMoment,
                max_strain_amplitude: 25 + Math.random() * 15,
                load_distribution: this.generateSimulatedDistributionPoints(baseMoment)
            },
            after_reduction: {
                root_bending_moment: afterMoment,
                max_strain_amplitude: (25 + Math.random() * 15) * (1 - reduction),
                load_distribution: this.generateSimulatedDistributionPoints(afterMoment)
            },
            control_strategy: {
                control_type: Math.random() > 0.7 ? 'Robust Model Predictive Control (RMPC)' : 'Model Predictive Control (MPC)',
                mpc_prediction_horizon: 20,
                mpc_control_horizon: 5,
                blade_pitch_angles: [
                    2 + Math.random() * 3,
                    2 + Math.random() * 3,
                    2 + Math.random() * 3
                ],
                pitch_rate_limit: 8,
                optimization_objective: 'Minimize root bending moment',
                constraints: [
                    'Pitch angle: -2° to 10°',
                    'Pitch rate: ±8°/s',
                    'Rotor speed: ±10% of rated'
                ]
            },
            fatigue_life_gain: {
                load_reduction_percentage: reduction * 100,
                life_extension_percentage: reduction * 100 * 0.6,
                remaining_life_before_hours: 60000 + Math.random() * 40000,
                additional_life_hours: 5000 + Math.random() * 10000,
                damage_rate_before: 1e-6,
                damage_rate_after: 1e-6 * (1 - reduction),
                damage_rate_reduction: 1e-6 * reduction
            },
            robust_control_info: {
                turbulence_regime: Math.random() > 0.5 ? 'high' : 'medium',
                turbulence_intensity: 0.05 + Math.random() * 0.15,
                gain_attenuation: Math.random() > 0.5 ? 0.5 : 0,
                constraint_softening_enabled: Math.random() > 0.7,
                ema_alpha: 0.15,
                control_smoothing: {
                    history_weight: 0.3
                }
            },
            timestamp: new Date().toISOString()
        };
    }

    generateSimulatedDistributionPoints(baseMoment) {
        const points = [];
        for (let i = 0; i < 3; i++) {
            const position = i * 8 + 2;
            const factor = 1 - (position / 20) * 0.4;
            points.push({
                position,
                moment: baseMoment * factor,
                strain: 30 + Math.random() * 20
            });
        }
        return points;
    }

    generateSimulatedComparison(turbineId, bladeId, section) {
        const reduction = 0.15 + Math.random() * 0.25;
        const baseStrain = 30 + Math.random() * 20;
        
        return {
            turbine_id: turbineId,
            blade_id: bladeId,
            section,
            average_strain_before: baseStrain,
            average_strain_after: baseStrain * (1 - reduction),
            peak_strain_before: baseStrain * 1.5,
            peak_strain_after: baseStrain * 1.5 * (1 - reduction),
            load_reduction_percentage: reduction * 100,
            fatigue_life_gain_percentage: reduction * 60,
            timestamp: new Date().toISOString()
        };
    }

    generateSimulatedMPCState() {
        return {
            wind_speed_filtered: 8 + Math.random() * 4,
            strain_filtered: 30 + Math.random() * 20,
            turbulence_intensity: 0.05 + Math.random() * 0.15,
            pitch_angles: [
                2 + Math.random() * 3,
                2 + Math.random() * 3,
                2 + Math.random() * 3
            ],
            last_pitch_adjustment: Math.random() * 2 - 1,
            constraint_violations: [],
            computational_time_ms: 5 + Math.random() * 10,
            prediction_horizon: 20,
            control_horizon: 5
        };
    }

    generateSimulatedMPCHistory(points) {
        const history = [];
        let baseAngles = [2, 2, 2];
        
        for (let i = 0; i < points; i++) {
            baseAngles = baseAngles.map(a => a + (Math.random() - 0.5) * 0.5);
            history.push({
                pitch_angles: baseAngles.map(a => Math.max(-2, Math.min(10, a))),
                wind_speed_filtered: 8 + Math.random() * 4,
                turbulence_intensity: 0.05 + Math.random() * 0.15,
                timestamp: new Date(Date.now() - (points - i) * 5000).toISOString()
            });
        }
        
        return history;
    }

    generateSimulatedDistribution() {
        const baseMoment = 2500;
        const reduction = 0.2;
        return {
            before_reduction: {
                load_distribution: this.generateSimulatedDistributionPoints(baseMoment)
            },
            after_reduction: {
                load_distribution: this.generateSimulatedDistributionPoints(baseMoment * (1 - reduction))
            }
        };
    }

    generateSimulatedPitchOptimization(windSpeed) {
        const basePitch = Math.max(0, (windSpeed - 10) * 0.8);
        return {
            turbine_id: 'WT001',
            wind_speed: windSpeed,
            optimal_pitch_angles: [
                basePitch + Math.random() * 2,
                basePitch + Math.random() * 2,
                basePitch + Math.random() * 2
            ],
            expected_load_reduction: 0.15 + Math.random() * 0.15,
            constraints_satisfied: true,
            computational_time_ms: 5 + Math.random() * 10
        };
    }

    generateSimulatedFatigueGain() {
        const reduction = 0.2 + Math.random() * 0.15;
        return {
            load_reduction_percentage: reduction * 100,
            life_extension_percentage: reduction * 100 * 0.6,
            remaining_life_before_hours: 60000,
            additional_life_hours: 5000 + Math.random() * 10000,
            damage_rate_before: 1e-6,
            damage_rate_after: 1e-6 * (1 - reduction)
        };
    }

    generateSimulatedRobustControlInfo() {
        const isHighTurbulence = Math.random() > 0.7;
        return {
            turbulence_regime: isHighTurbulence ? 'high' : 'medium',
            turbulence_intensity: isHighTurbulence ? 0.15 + Math.random() * 0.1 : 0.05 + Math.random() * 0.08,
            gain_attenuation: isHighTurbulence ? 0.5 : 0,
            constraint_softening_enabled: isHighTurbulence,
            constraint_softening_margin: isHighTurbulence ? 2 : 0,
            ema_alpha_wind: 0.15,
            ema_alpha_strain: 0.1,
            control_smoothing: {
                history_weight: 0.3,
                max_smoothing_gain: 0.5
            }
        };
    }
}

window.loadMitigationSimulator = new LoadMitigationSimulator();
